//! Op outputs: the text rendering trait, the rendered pair, and [`declare_output!`].

use crate::ctx::{Format, GlobalOpts};
use caster_contracts::{CasterError, ErrorCode};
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
}

/// An op's output as the adapters need it: the JSON `data` of the envelope and the text form.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rendered {
    pub json: Value,
    pub text: String,
}

/// Serialises an output and renders its text.
pub fn render<T: Serialize + RenderText + ?Sized>(out: &T, opts: &RenderOpts) -> Result<Rendered, CasterError> {
    let json = serde_json::to_value(out)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "the op output does not serialise to JSON"))?;
    let mut text = String::new();
    out.render_text(&mut text, opts);
    Ok(Rendered { json, text })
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
