//! Op outputs: the text rendering trait, the rendered pair, and [`declare_output!`].

use crate::ctx::{Format, GlobalOpts};
use crate::env::EnvFacts;
use caster_contracts::{CasterError, ErrorCode, Warning};
use serde::Serialize;
use serde_json::Value;

/// How text output is rendered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RenderOpts {
    /// `text` or `md` (the JSON formats do not render text).
    pub format: Format,
    /// Colour is allowed: the `text` format, not `--no-color` or `NO_COLOR`, and stdout is a terminal that takes
    /// colour (or `CLICOLOR_FORCE` is set); see [`RenderOpts::from_env`].
    pub color: bool,
    /// `--quiet`: the shortest useful text.
    pub quiet: bool,
}

impl RenderOpts {
    /// The render options of the global flags. Colour also needs the `text` format and a terminal on stdout.
    pub fn from_opts(o: &GlobalOpts, stdout_tty: bool) -> Self {
        Self {
            format: o.format,
            color: plain_text(o) && !o.no_color && stdout_tty,
            quiet: o.quiet,
        }
    }

    /// The render options of the global flags and the environment. Colour is on for the `text` format on a
    /// terminal; `--no-color`, a non-empty `NO_COLOR` and the other formats (`json`, `jsonl`, `md`) turn it off.
    /// A `CLICOLOR_FORCE` other than empty or `0` turns it on without a terminal (a capture for the images);
    /// without a force, a terminal that declines colour (`TERM=dumb`, `CLICOLOR=0`) gets none.
    pub fn from_env(o: &GlobalOpts, env: &EnvFacts) -> Self {
        let set = |k: &str| env.get(k).is_some_and(|v| !v.is_empty());
        let forced = env.get("CLICOLOR_FORCE").is_some_and(|v| !v.is_empty() && v != "0");
        let declined = env.get("TERM") == Some("dumb") || env.get("CLICOLOR") == Some("0");
        let mut r = Self::from_opts(o, forced || (env.stdout_tty && !declined));
        r.color = r.color && !set("NO_COLOR");
        r
    }

    /// Strong text (bold): the subject of a line, an ID.
    pub fn strong(&self, s: &str) -> String {
        self.paint(SGR_STRONG, s)
    }

    /// Secondary text (faint): payloads, sources, what can be skimmed.
    pub fn dim(&self, s: &str) -> String {
        self.paint(SGR_DIM, s)
    }

    /// The accent (amber in the cockpit): what is ready, what to do next, a warning.
    pub fn accent(&self, s: &str) -> String {
        self.paint(SGR_ACCENT, s)
    }

    /// The owner (cyan in the cockpit): owner questions, gates and acts.
    pub fn owner(&self, s: &str) -> String {
        self.paint(SGR_OWNER, s)
    }

    /// Done or passed (green).
    pub fn good(&self, s: &str) -> String {
        self.paint(SGR_GOOD, s)
    }

    /// Alarms only (red): a failure, a refusal, a finding that blocks.
    pub fn alarm(&self, s: &str) -> String {
        self.paint(SGR_ALARM, s)
    }

    /// `s` between an SGR sequence and a reset when colour is on; `s` unchanged otherwise or when it is empty.
    fn paint(&self, sgr: &str, s: &str) -> String {
        if self.color && !s.is_empty() {
            format!("\u{1b}[{sgr}m{s}\u{1b}[{SGR_RESET}m")
        } else {
            s.to_string()
        }
    }
}

// The CLI's one palette: the cockpit's roles in the terminal's own 16 colours, so its theme keeps them readable
// on a dark or a light background. Bold for the subject, faint for detail, yellow for the accent (the cockpit's
// amber), cyan for the owner, green for done and red for alarms only.
const SGR_STRONG: &str = "1";
const SGR_DIM: &str = "2";
const SGR_ACCENT: &str = "33";
const SGR_OWNER: &str = "36";
const SGR_GOOD: &str = "32";
const SGR_ALARM: &str = "31";
const SGR_RESET: &str = "0";

/// The `text` format: the only one that may carry colour.
fn plain_text(o: &GlobalOpts) -> bool {
    o.format == Format::Text && !o.json
}

/// Rendered text as it may reach a terminal. Renderers print plan titles, brief text, evidence and reviewer
/// findings verbatim, and any of them may hold control characters (a TOML `"\u001b[2J"` is a valid title). Every
/// control character other than a newline and a tab is dropped (C0, DEL and C1, so an `ESC` too), except, when
/// colour is on, the palette's own SGR sequences. A palette sequence still open at the end of a line is reset
/// there, so a stray one cannot recolour the lines after it. Without colour the text has no `ESC` at all.
pub fn terminal_safe(text: &str, color: bool) -> String {
    if !text.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut open = false;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c == '\u{1b}'
            && color
            && let Some(code) = palette_sgr(rest)
        {
            let n = code.len() + 3;
            out.push_str(&rest[..n]);
            open = code != SGR_RESET;
            rest = &rest[n..];
            continue;
        }
        if c == '\n' && open {
            out.push_str("\u{1b}[0m");
            open = false;
        }
        if !c.is_control() || c == '\n' || c == '\t' {
            out.push(c);
        }
        rest = &rest[c.len_utf8()..];
    }
    if open {
        out.push_str("\u{1b}[0m");
    }
    out
}

/// The code of the palette SGR sequence (`ESC [ code m`) at the start of `s`, if one is there.
fn palette_sgr(s: &str) -> Option<&'static str> {
    let body = s.strip_prefix("\u{1b}[")?;
    [
        SGR_RESET, SGR_STRONG, SGR_DIM, SGR_ACCENT, SGR_OWNER, SGR_GOOD, SGR_ALARM,
    ]
    .into_iter()
    .find(|code| body.strip_prefix(code).is_some_and(|t| t.starts_with('m')))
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

/// Serialises an output and renders its text, made [`terminal_safe`].
pub fn render<T: Serialize + RenderText + ?Sized>(out: &T, opts: &RenderOpts) -> Result<Rendered, CasterError> {
    let json = serde_json::to_value(out)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "the op output does not serialise to JSON"))?;
    let mut raw = String::new();
    out.render_text(&mut raw, opts);
    let text = terminal_safe(&raw, opts.color);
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

    fn colour(format: Format, no_color: bool, vars: &[(&str, &str)], tty: bool) -> bool {
        let o = GlobalOpts {
            format,
            json: matches!(format, Format::Json | Format::Jsonl),
            no_color,
            ..GlobalOpts::default()
        };
        let vars = vars.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect();
        RenderOpts::from_env(&o, &EnvFacts::from_vars(vars, false, tty)).color
    }

    #[test]
    fn render_colour_follows_terminal_flags_and_environment() {
        assert!(colour(Format::Text, false, &[], true), "a terminal gets colour");
        assert!(!colour(Format::Text, false, &[], false), "a pipe gets none");
        assert!(!colour(Format::Text, true, &[], true), "--no-color");
        assert!(!colour(Format::Text, false, &[("NO_COLOR", "1")], true), "NO_COLOR");
        assert!(
            colour(Format::Text, false, &[("NO_COLOR", "")], true),
            "an empty NO_COLOR is unset"
        );
        assert!(colour(Format::Text, false, &[("CLICOLOR_FORCE", "1")], false), "forced");
        assert!(
            !colour(Format::Text, false, &[("CLICOLOR_FORCE", "0")], false),
            "0 forces nothing"
        );
        let both = [("CLICOLOR_FORCE", "1"), ("NO_COLOR", "1")];
        assert!(!colour(Format::Text, false, &both, true), "NO_COLOR wins over a force");
        assert!(
            !colour(Format::Text, true, &[("CLICOLOR_FORCE", "1")], true),
            "--no-color wins over a force"
        );
        assert!(!colour(Format::Text, false, &[("TERM", "dumb")], true), "TERM=dumb");
        assert!(!colour(Format::Text, false, &[("CLICOLOR", "0")], true), "CLICOLOR=0");
        assert!(colour(Format::Text, false, &[("CLICOLOR", "1")], true), "CLICOLOR=1");
        assert!(
            colour(Format::Text, false, &[("TERM", "xterm-256color")], true),
            "a colour TERM"
        );
        let declined_but_forced = [("TERM", "dumb"), ("CLICOLOR", "0"), ("CLICOLOR_FORCE", "1")];
        assert!(
            colour(Format::Text, false, &declined_but_forced, false),
            "a force wins over a declining terminal"
        );
        for f in [Format::Json, Format::Jsonl, Format::Md] {
            assert!(
                !colour(f, false, &[("CLICOLOR_FORCE", "1")], true),
                "{f:?} never colours"
            );
        }
    }

    #[test]
    fn render_palette_paints_only_with_colour() {
        let mut o = RenderOpts::default();
        assert_eq!(o.alarm("x"), "x");
        assert_eq!(o.strong(""), "");
        o.color = true;
        assert_eq!(o.alarm("x"), "\u{1b}[31mx\u{1b}[0m");
        assert_eq!(o.strong(""), "", "nothing to paint, no sequence");
        let all = [
            o.strong("a"),
            o.dim("a"),
            o.accent("a"),
            o.owner("a"),
            o.good("a"),
            o.alarm("a"),
        ];
        let sgr: Vec<&str> = all.iter().map(|s| &s[2..s.find('m').unwrap()]).collect();
        assert_eq!(
            sgr,
            ["1", "2", "33", "36", "32", "31"],
            "six tones, 16-colour codes only"
        );
    }

    #[test]
    fn render_text_drops_control_characters_but_the_palette() {
        let hostile = "title \u{1b}[2J\u{7}bell\r\u{9b}31m\u{7f}\tok\n";
        assert_eq!(terminal_safe(hostile, false), "title [2Jbell31m\tok\n");
        assert_eq!(
            terminal_safe(hostile, true),
            "title [2Jbell31m\tok\n",
            "not a palette sequence"
        );
        assert_eq!(terminal_safe("plain\n", true), "plain\n");

        let o = RenderOpts {
            color: true,
            ..RenderOpts::default()
        };
        let painted = format!("{} and {}\n", o.strong("id"), o.alarm("failed"));
        assert_eq!(
            terminal_safe(&painted, true),
            painted,
            "the palette's own sequences stay"
        );
        assert!(
            !terminal_safe(&painted, false).contains('\u{1b}'),
            "no colour, no ESC (a renderer paints nothing then)"
        );

        // A stray palette sequence from a title is closed at the end of its line.
        assert_eq!(
            terminal_safe("a \u{1b}[31mred\nnext\n", true),
            "a \u{1b}[31mred\u{1b}[0m\nnext\n"
        );
        assert_eq!(terminal_safe("a \u{1b}[33mopen", true), "a \u{1b}[33mopen\u{1b}[0m");
        assert_eq!(terminal_safe("\u{1b}[", true), "[", "a cut sequence is text");
    }

    #[derive(Serialize)]
    struct Titled(&'static str);

    impl RenderText for Titled {
        fn render_text(&self, out: &mut String, opts: &RenderOpts) {
            out.push_str(&opts.strong(self.0));
            out.push('\n');
        }
    }

    #[test]
    fn render_makes_every_text_terminal_safe() {
        let t = Titled("x\u{1b}]0;title\u{7}y");
        let mut o = RenderOpts::default();
        let plain = render(&t, &o).unwrap();
        assert_eq!(plain.text, "x]0;titley\n");
        assert_eq!(
            plain.json,
            serde_json::json!("x\u{1b}]0;title\u{7}y"),
            "the data keeps the value"
        );
        o.color = true;
        assert_eq!(render(&t, &o).unwrap().text, "\u{1b}[1mx]0;titley\u{1b}[0m\n");
    }
}
