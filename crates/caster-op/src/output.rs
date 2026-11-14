//! Op outputs: the text rendering trait, the rendered pair, and [`declare_output!`].

use crate::ctx::{Format, GlobalOpts};
use caster_contracts::{CasterError, ErrorCode, Warning};
use serde::Serialize;
use serde_json::Value;

/// How text output is rendered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RenderOpts {
    /// `text` or `md` (the JSON formats do not render text).
    pub format: Format,
    /// Colour is allowed: not `--no-color`, and stdout is a terminal.
    pub color: bool,
    /// `--quiet`: the shortest useful text.
    pub quiet: bool,
}

impl RenderOpts {
    /// The render options of the global flags. Colour also needs a terminal on stdout.
    pub fn from_opts(o: &GlobalOpts, stdout_tty: bool) -> Self {
        Self {
            format: o.format,
            color: !o.no_color && stdout_tty,
            quiet: o.quiet,
        }
    }
}

/// The human-readable form of an output. Text is compact by default (architecture §8.1); agents use `--json`.
pub trait RenderText {
    fn render_text(&self, out: &mut String, opts: &RenderOpts);

    /// The data contract of this output when it is not the op's own: `status --card` serves
    /// `caster.status.card/1` from an op whose contract is `caster.status/1` (architecture §8.2).
    fn data_contract(&self) -> Option<&'static str> {
        None
    }
}

/// An op's output as the adapters need it: the JSON `data` of the envelope and the text form.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rendered {
    pub json: Value,
    pub text: String,
    /// The envelope's `warnings`. [`render`] fills them from the coded entries of the output's top-level
    /// `warnings` list (see [`data_warnings`]); a caller that builds a `Rendered` itself sets them directly.
    pub warnings: Vec<Warning>,
    /// The envelope's `data_contract` when it is not the op's (see [`RenderText::data_contract`]).
    pub data_contract: Option<&'static str>,
}

/// Serialises an output and renders its text.
pub fn render<T: Serialize + RenderText + ?Sized>(out: &T, opts: &RenderOpts) -> Result<Rendered, CasterError> {
    let json = serde_json::to_value(out)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "the op output does not serialise to JSON"))?;
    let mut text = String::new();
    out.render_text(&mut text, opts);
    let warnings = data_warnings(&json);
    Ok(Rendered {
        json,
        text,
        warnings,
        data_contract: out.data_contract(),
    })
}

/// The envelope warnings carried by an op's data: each entry of its top-level `warnings` list that is a
/// `{code, message}` object, or a string that starts with a `W_` code (`"W_OVERLAP: G2-S3 touches src/**"`).
/// Entries without a code stay in the data only.
pub fn data_warnings(data: &Value) -> Vec<Warning> {
    let Some(Value::Array(items)) = data.get("warnings") else {
        return Vec::new();
    };
    items.iter().filter_map(coded_warning).collect()
}

fn coded_warning(item: &Value) -> Option<Warning> {
    match item {
        Value::Object(m) => {
            let code = m.get("code")?.as_str()?;
            let message = m.get("message").and_then(Value::as_str).unwrap_or_default();
            is_warning_code(code).then(|| Warning::new(code, message))
        }
        Value::String(s) => {
            let end = s
                .find(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
                .unwrap_or(s.len());
            let (code, rest) = s.split_at(end);
            if !is_warning_code(code) || !(rest.is_empty() || rest.starts_with([':', ' '])) {
                return None;
            }
            let message = rest.trim_start_matches(':').trim();
            Some(Warning::new(code, message))
        }
        _ => None,
    }
}

/// `W_` followed by upper-case words: `W_STALE_WORKTREE`.
fn is_warning_code(code: &str) -> bool {
    code.strip_prefix("W_").is_some_and(|rest| {
        !rest.is_empty()
            && rest.starts_with(|c: char| c.is_ascii_uppercase())
            && rest
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
    })
}

/// Pretty JSON as text, followed by a newline: the placeholder rendering of an output that has no text form yet.
pub fn render_json<T: Serialize + ?Sized>(v: &T, out: &mut String) {
    match serde_json::to_string_pretty(v) {
        Ok(s) => {
            out.push_str(&s);
            out.push('\n');
        }
        Err(_) => out.push_str("(the output does not serialise to JSON)\n"),
    }
}

/// Declares a local transparent wrapper `Name<T>` for op outputs.
///
/// An op's `Output` is usually a `caster-contracts` type, and [`RenderText`] lives in this crate, so the orphan
/// rule forbids a family crate to implement one for the other. The wrapper is local to the family crate, which
/// therefore owns the text rendering of its outputs: `impl RenderText for Out<SliceList> { ... }`.
///
/// `Name<T>` serialises exactly as `T` and has exactly `T`'s JSON Schema (name, ID and body), so the envelope
/// data and the MCP `outputSchema` are those of the data contract. It converts from `T` and derefs to it.
///
/// ```
/// caster_op::declare_output!(
///     /// The outputs of this crate's ops.
///     pub Out
/// );
/// let out: Out<u32> = 7.into();
/// assert_eq!(serde_json::to_string(&out).unwrap(), "7");
/// ```
#[macro_export]
macro_rules! declare_output {
    ($(#[$meta:meta])* $vis:vis $name:ident) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Default, PartialEq)]
        $vis struct $name<T>(pub T);

        impl<T> ::core::convert::From<T> for $name<T> {
            fn from(v: T) -> Self {
                Self(v)
            }
        }

        impl<T> ::core::ops::Deref for $name<T> {
            type Target = T;
            fn deref(&self) -> &T {
                &self.0
            }
        }

        impl<T> ::core::ops::DerefMut for $name<T> {
            fn deref_mut(&mut self) -> &mut T {
                &mut self.0
            }
        }

        impl<T: $crate::__private::serde::Serialize> $crate::__private::serde::Serialize for $name<T> {
            fn serialize<S: $crate::__private::serde::Serializer>(
                &self,
                serializer: S,
            ) -> ::core::result::Result<S::Ok, S::Error> {
                self.0.serialize(serializer)
            }
        }

        impl<T: $crate::schemars::JsonSchema> $crate::schemars::JsonSchema for $name<T> {
            fn inline_schema() -> bool {
                T::inline_schema()
            }
            fn schema_name() -> ::std::borrow::Cow<'static, str> {
                T::schema_name()
            }
            fn schema_id() -> ::std::borrow::Cow<'static, str> {
                T::schema_id()
            }
            fn json_schema(generator: &mut $crate::schemars::SchemaGenerator) -> $crate::schemars::Schema {
                T::json_schema(generator)
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn coded_warnings_are_lifted_from_the_data() {
        let data = json!({"warnings": [
            "W_OVERLAP: G2-S3 touches src/parser/**",
            "W_STALE_WORKTREE 2 merged worktrees",
            "W_UNDECIDED",
            {"code": "W_MISSING", "message": "no brief"},
            "3 slices ready",
            "W_lower: not a code",
            "W_OVERLAPPING-x",
            {"code": "OVERLAP", "message": "no W_ prefix"},
            7
        ]});
        let w: Vec<(String, String)> = data_warnings(&data).into_iter().map(|w| (w.code, w.message)).collect();
        let pairs: Vec<(&str, &str)> = w.iter().map(|(c, m)| (c.as_str(), m.as_str())).collect();
        assert_eq!(
            pairs,
            [
                ("W_OVERLAP", "G2-S3 touches src/parser/**"),
                ("W_STALE_WORKTREE", "2 merged worktrees"),
                ("W_UNDECIDED", ""),
                ("W_MISSING", "no brief"),
            ]
        );
        assert!(data_warnings(&json!({"rows": []})).is_empty());
        assert!(data_warnings(&json!([1, 2])).is_empty());
    }
}
