//! The plan file (`plan.toml`, architecture §6.6): `[[slice]] id, title, depends = [], executor = "claude",
//! gate = "", touches = []`.
//!
//! [`add`] appends a `[[slice]]` table as text, so the comments and layout of the existing file are kept.

use crate::FormatError;
use crate::secrets;
use caster_contracts::flow::{Plan, PlannedSlice};
use std::collections::BTreeSet;

/// Parses the plan. Every slice needs an `id`, and no ID appears twice. A slice's `goal` reads with `\n` line
/// breaks whatever the file's are (a file with `\r\n` holds them inside a multi-line string too).
pub fn parse(text: &str) -> Result<Plan, FormatError> {
    let mut plan: Plan = toml::from_str(text).map_err(|e| FormatError::Syntax {
        line: e.span().map_or(1, |s| line_at(text, s.start)),
        message: e.message().trim().to_string(),
    })?;
    for s in &mut plan.slice {
        if s.goal.contains('\r') {
            s.goal = s.goal.replace("\r\n", "\n");
        }
    }
    let mut seen = BTreeSet::new();
    for (i, s) in plan.slice.iter().enumerate() {
        if s.id.trim().is_empty() {
            return Err(FormatError::Invalid(format!("[[slice]] number {} has no id", i + 1)));
        }
        if !seen.insert(s.id.as_str()) {
            return Err(FormatError::Invalid(format!("slice {} is planned twice", s.id)));
        }
    }
    Ok(plan)
}

/// The plan with a slice added. The existing text must parse, the slice needs an ID that is not planned yet, and
/// its text passes the secret lint.
pub fn add(text: &str, s: &PlannedSlice) -> Result<String, FormatError> {
    let plan = parse(text)?;
    if s.id.trim().is_empty() {
        return Err(FormatError::Missing("the slice's id".into()));
    }
    if plan.slice.iter().any(|p| p.id == s.id) {
        return Err(FormatError::Invalid(format!("slice {} is already planned", s.id)));
    }
    let table = render_slice(s)?;
    secrets::check(&table)?;
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = String::from(text);
    if !out.trim().is_empty() {
        if !out.ends_with('\n') {
            out.push_str(nl);
        }
        if !out.ends_with("\n\n") && !out.ends_with("\r\n\r\n") {
            out.push_str(nl);
        }
    } else {
        out.clear();
    }
    out.push_str(&if nl == "\n" { table } else { table.replace('\n', nl) });
    Ok(out)
}

/// The whole plan in its canonical layout.
pub fn render(p: &Plan) -> Result<String, FormatError> {
    let mut out = String::new();
    for (i, s) in p.slice.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&render_slice(s)?);
    }
    Ok(out)
}

/// One `[[slice]]` table.
fn render_slice(s: &PlannedSlice) -> Result<String, FormatError> {
    let err = |e: toml::ser::Error| FormatError::Invalid(format!("the slice does not serialise: {e}"));
    // The route is a nested table, which the serializer would print as a top-level `[route]` table: write it as an
    // inline table after the scalar keys instead, so it stays inside this `[[slice]]`.
    let mut flat = s.clone();
    let route = flat.route.take();
    let mut body = toml::to_string(&flat).map_err(err)?;
    if let Some(r) = route {
        let mut t = toml::map::Map::new();
        t.insert("rule".into(), toml::Value::String(r.rule));
        t.insert("why".into(), toml::Value::String(r.why));
        body.push_str(&format!("route = {}\n", toml::Value::Table(t)));
    }
    Ok(format!("[[slice]]\n{body}"))
}

fn line_at(text: &str, offset: usize) -> u32 {
    let n = text[..offset.min(text.len())].matches('\n').count() + 1;
    u32::try_from(n).unwrap_or(u32::MAX)
}
