//! The sh and PowerShell lexer (architecture §11): segments split on `; && || | & newline`, quotes and escapes
//! resolved, `$( )` and backticks as nested segments, wrappers unwrapped (`sh -c`, `pwsh -Command`, `cmd /c`,
//! `eval`, `env`, `command`, `exec`, `nohup`, `time`, `xargs`), environment prefixes kept with their segment,
//! and recursion stopped at depth 3.
//!
//! It parses the command the way the shell would rather than stripping quotes: a flag inside a quoted commit
//! message stays one word of data. Nested commands (`$( )`, backticks, `<( )`, heredoc substitutions,
//! `find -exec`) come out before the command that contains them, because they run first. A word whose value is
//! only known when the command runs (an unknown variable, a substitution) is marked dynamic; a segment whose
//! command name is dynamic is marked so that the rules can refuse it.

use crate::Shell;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// One simple command after unwrapping.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct Segment {
    /// The command words with quotes and escapes resolved. Git's global options (`-C`, `-c`, `--git-dir` ...)
    /// stay in place for the git argv model.
    pub argv: Vec<String>,
    /// Environment assignments that apply to this segment: POSIX `K=V cmd`, `env K=V cmd`, and PowerShell
    /// `$env:K = "V"` from an earlier segment of the same command.
    pub env: Vec<(String, String)>,
    /// Redirection targets (`>`, `>>`, `2>`, `Out-File`, `Set-Content`), as written.
    pub redirects: Vec<String>,
    /// 0 for a top-level segment; 1 or more inside `sh -c`, `$( )`, backticks or `eval`.
    pub depth: u8,
    /// The command name is dynamic (`$X`, `$(...)`, `iex`), so no rule can know what runs.
    pub dynamic: bool,
}

/// A command the lexer cannot split, for example an unterminated quote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("cannot parse the command at byte {offset}: {message}")]
#[non_exhaustive]
pub struct LexError {
    /// Byte offset into the command.
    pub offset: usize,
    /// A fixed description, never the command text.
    pub message: String,
}

impl LexError {
    pub fn new(offset: usize, message: impl Into<String>) -> Self {
        Self {
            offset,
            message: message.into(),
        }
    }
}

/// The deepest nesting the lexer follows: a command inside `sh -c`, `$( )`, backticks or `eval` is one level
/// deeper than the command that holds it. Anything deeper is a [`LexError`].
pub const MAX_DEPTH: u8 = 3;

/// Groups and blocks that do not add a depth level (`( )`, `{ }`) still nest the parser; this bounds them.
const MAX_NEST: u32 = 64;

/// Splits a command into its segments, nested ones included.
pub fn split(command: &str, shell: Shell) -> Result<Vec<Segment>, LexError> {
    Ok(lex(command, shell)?.into_iter().map(Seg::into_segment).collect())
}

// ---------------------------------------------------------------------------------------------------------------
// The internal model, richer than `Segment`: the rules read it directly.

/// The syntax a command string is written in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Dialect {
    #[default]
    Sh,
    Pwsh,
    /// `cmd.exe`, reached only through `cmd /c`.
    Cmd,
}

/// One word of a command.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Word {
    pub text: String,
    /// Part of the word is only known when the command runs.
    pub dynamic: bool,
    /// The word holds a quoted or escaped part.
    pub quoted: bool,
    /// The word starts with a quote (in PowerShell, an expression rather than a command name).
    pub first_quoted: bool,
    /// The word holds an unquoted glob character.
    pub glob: bool,
    /// A PowerShell script block whose content was lexed as nested segments.
    pub block: bool,
    /// The word calls a .NET member: `$f.Delete()`, `[IO.File]::WriteAllText(...)`, `$items.ForEach('x')`.
    pub invokes: bool,
    /// sh: the word holds an unquoted `{`, or is one of the words a brace expansion made (`{a,b}`, `{1..3}`).
    pub brace: bool,
    /// sh: the word holds an extended glob (`@(..)`, `+(.)`, `!(x)`), which a shell with `extglob` expands.
    pub extglob: bool,
    /// sh: part of the text is the value of a variable the lexer knew, put in before brace expansion would run.
    pub substituted: bool,
}

impl AsRef<str> for Word {
    fn as_ref(&self) -> &str {
        &self.text
    }
}

impl Word {
    pub(crate) fn lit(text: impl Into<String>) -> Self {
        Word {
            text: text.into(),
            ..Word::default()
        }
    }
}

/// What follows a segment.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Sep {
    #[default]
    End,
    Seq,
    And,
    Or,
    Pipe,
    Background,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RedirOp {
    Write,
    Append,
    Read,
    ReadWrite,
}

/// A redirection to or from a file. Descriptor duplications (`2>&1`) are not kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Redir {
    pub op: RedirOp,
    /// The redirection covers standard output (`>`, `1>`, `&>`, `*>`), not only another descriptor.
    pub stdout: bool,
    pub target: Word,
}

impl Redir {
    pub(crate) fn writes(&self) -> bool {
        matches!(self.op, RedirOp::Write | RedirOp::Append | RedirOp::ReadWrite)
    }
}

/// One simple command, as the rules see it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Seg {
    pub words: Vec<Word>,
    pub env: Vec<(String, String)>,
    pub redirects: Vec<Redir>,
    pub depth: u8,
    pub dynamic: bool,
    pub sep: Sep,
    pub dialect: Dialect,
    /// The arguments are completed from standard input (`xargs`), so they are unknown.
    pub stdin_args: bool,
    /// The command was started detached from the call (`nohup`, `setsid`, `Start-Process` without `-Wait`).
    pub detached: bool,
    /// The directory the command runs in, when a wrapper names one (`env -C`, `-WorkingDirectory`).
    pub chdir: Option<Word>,
    /// PowerShell code that no command name shows: a .NET member call (`$f.Delete()`,
    /// `[IO.File]::WriteAllText(...)`) or an assignment to a member or provider path (`$f.IsReadOnly = 1`,
    /// `${c:.txt} = 'x'`). The segment is kept even when its words are an expression and were dropped.
    pub net_member: bool,
    /// sh: the segment may run in a subshell or only on a condition: inside `( )`, a compound command (`{ }`,
    /// `if`, a loop, `case`) or a pipeline. A change of directory there may not outlast it, or may not happen.
    pub scoped: bool,
    /// sh: a function was defined here (no words): a later command may be its name and run its body, which can
    /// change the directory unseen.
    pub funcdef: bool,
    /// sh: the variable a `for NAME in` or `select NAME in` loop sets in this shell (SEC.c2), on the segment that
    /// opens the loop (no words).
    pub loop_var: Option<String>,
    /// The PowerShell code a `pwsh -Command` or `-EncodedCommand` wrapper ran this segment from (decoded), or the
    /// whole PowerShell tool command for its .NET member calls and WMI or CIM process calls, for the rules that
    /// judge the whole line rather than one command (R-OWN-01's desktop-app check).
    pub pwsh_text: Option<String>,
    /// The command words of the wrappers this segment was unwrapped from, outermost first, as written: `sh` of
    /// `sh -c 'cat x'`, `cmd` of `cmd /c type x`, `env`, `xargs`, `npx`, `Start-Process` ... Each one is a
    /// program (or a builtin) that runs as well, and it is what looks up the next one.
    pub wrappers: Vec<String>,
    /// sh: a marker (no words) for an arithmetic evaluation that may read data, and its text (SEC.c). bash
    /// evaluates a variable's value in arithmetic as an expression of its own, and an array subscript there expands
    /// its command substitutions, so a value that holds `a[$(cmd)]` runs `cmd`: `$((x))`, `$[x]`, `((x))`, `let`,
    /// `[[ x -eq 1 ]]`, `${a[i]}`, `${s:i}`, `${!r}`, `declare -i`, a subscript a builtin assigns or tests
    /// (`read 'a[i]'`, `test -v`), an array key (`a=([i]=1)`). Only literal numbers clear it. A prompt expansion
    /// (`${x@P}`, a builtin that sets `PS4` for `set -x`), where `$(cmd)` runs, is marked alike.
    pub arith: Option<String>,
    /// The wrappers that start this segment's command in another environment or console than the agent's (SEC.c2),
    /// outermost first: caster's owner acts and writers read the agent's marker variables in the environment the
    /// program gets, and an owner act also its console and its ancestors.
    pub fresh: Vec<Fresh>,
    /// What this segment defines under a name a later command may run (SEC.c2), when no command word shows it: a
    /// function (`f() {..}`, `function f`), a PowerShell alias or function variable (`$alias:x = ..`,
    /// `${function:x} = ..`). The command forms (`alias`, `Set-Alias` ...) are read from the words.
    pub defs: Vec<Def>,
}

/// How a wrapper starts the command it runs elsewhere than in the agent's environment (SEC.c2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Fresh {
    /// The environment is cleared or replaced: `env -i`, `exec -c`, `sudo`, `wsl` (a Linux environment, which gets
    /// Windows variables only through `WSLENV`), `Start-Process -UseNewEnvironment`, `-Environment`, `-Credential` or
    /// `-Verb RunAs`. The form, as the deny names it.
    Cleared(String),
    /// A variable is removed from it: `env -u NAME`.
    Unset(String),
    /// A console of its own (`start`, `Start-Process` without `-NoNewWindow`): a terminal on its standard streams,
    /// and no agent among its ancestors once the wrapper exits. The form.
    Console(String),
}

/// A name defined so that a later command runs something else under it (SEC.c2): an alias, or a function.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Def {
    /// An alias; else a function.
    pub alias: bool,
    /// The name defined, as written (a PowerShell scope or drive prefix included).
    pub name: Word,
    /// What an alias runs, or a function's body when it is text rather than a body the lexer read (`$function:f =
    /// 'code'`); `None` for a function whose body was read as commands of its own.
    pub value: Option<Word>,
}

impl Seg {
    fn into_segment(self) -> Segment {
        Segment {
            argv: self.words.into_iter().map(|w| w.text).collect(),
            env: self.env,
            redirects: self
                .redirects
                .into_iter()
                .filter(Redir::writes)
                .map(|r| r.target.text)
                .collect(),
            depth: self.depth,
            dynamic: self.dynamic || self.arith.is_some(),
        }
    }

    pub(crate) fn argv(&self) -> Vec<String> {
        self.words.iter().map(|w| w.text.clone()).collect()
    }
}

/// The lowercase basename of a command word without an executable extension: `C:\Git\cmd\git.exe` → `git`.
pub(crate) fn command_name(word: &str) -> String {
    let base = word.rsplit(['/', '\\']).next().unwrap_or(word).to_lowercase();
    if let Some((stem, ext)) = base.rsplit_once('.')
        && !stem.is_empty()
        && matches!(
            ext,
            "exe" | "com" | "cmd" | "bat" | "ps1" | "sh" | "bash" | "py" | "pyw" | "js" | "mjs" | "cjs"
        )
    {
        return stem.to_string();
    }
    base
}

type Env = Vec<(String, String)>;
type R<T> = Result<T, LexError>;

/// Lexes a top-level command.
pub(crate) fn lex(command: &str, shell: Shell) -> R<Vec<Seg>> {
    let dialect = match shell {
        Shell::PowerShell => Dialect::Pwsh,
        _ => Dialect::Sh,
    };
    let mut segs = lex_str(command, dialect, 0, Vec::new(), HashMap::new(), 0)?;
    if dialect == Dialect::Pwsh {
        // A PowerShell tool command is PowerShell code itself: its .NET member calls and WMI or CIM process
        // calls keep the whole command, as a `pwsh -Command` wrapper's segments keep the wrapper's code.
        for s in &mut segs {
            let process_call = s
                .words
                .first()
                .is_some_and(|w| PWSH_PROCESS_CALLS.contains(&command_name(&w.text).as_str()));
            if s.dialect == Dialect::Pwsh && s.pwsh_text.is_none() && (s.net_member || process_call) {
                s.pwsh_text = Some(command.to_string());
            }
        }
    }
    Ok(segs)
}

/// PowerShell cmdlets that start a process from a command line given in their arguments, often inside a
/// hashtable the words do not show (`Invoke-CimMethod -Arguments @{CommandLine='...'}`).
const PWSH_PROCESS_CALLS: &[&str] = &["invoke-wmimethod", "iwmi", "invoke-cimmethod"];

fn lex_str(src: &str, dialect: Dialect, depth: u8, env: Env, vars: HashMap<String, String>, nest: u32) -> R<Vec<Seg>> {
    if depth > MAX_DEPTH {
        return Err(LexError::new(0, "the command nests deeper than 3 levels"));
    }
    let mut lx = Lx::new(src, dialect, vars, nest);
    let mut env = env;
    lx.parse_list(None, depth, &mut env)?;
    Ok(lx.out)
}

#[derive(Debug, Default)]
struct Raw {
    words: Vec<Word>,
    assigns: Vec<(String, String, bool)>,
    redirects: Vec<Redir>,
    /// PowerShell call operator `&` (or dot-sourcing) before the command name.
    call: bool,
    /// `name()`: a sh function definition; its body follows as segments of its own.
    funcdef: bool,
}

struct Heredoc {
    delim: String,
    strip_tabs: bool,
    expand: bool,
    depth: u8,
    env: Env,
}

#[derive(Default)]
struct WordBuf {
    words: Vec<Word>,
    cur: Word,
    started: bool,
}

impl WordBuf {
    fn push_char(&mut self, c: char) {
        self.cur.text.push(c);
        self.started = true;
    }

    fn push_str(&mut self, s: &str) {
        self.cur.text.push_str(s);
        self.started = true;
    }

    fn mark_quoted(&mut self) {
        if !self.started {
            self.cur.first_quoted = true;
        }
        self.cur.quoted = true;
        self.started = true;
    }

    /// An unquoted expansion: its value is split into fields on whitespace.
    fn split_value(&mut self, value: &str) {
        let ws = |c: char| c == ' ' || c == '\t' || c == '\n';
        if value.is_empty() {
            return;
        }
        if value.starts_with(ws) {
            self.break_word();
        }
        for (i, part) in value.split(ws).filter(|p| !p.is_empty()).enumerate() {
            if i > 0 {
                self.break_word();
            }
            self.cur.substituted = true;
            self.push_str(part);
        }
        if value.ends_with(ws) {
            self.break_word();
        }
    }

    fn break_word(&mut self) {
        if self.started {
            self.words.push(std::mem::take(&mut self.cur));
            self.started = false;
        }
    }

    fn finish(mut self) -> Vec<Word> {
        self.break_word();
        self.words
    }
}

enum Step {
    Done,
    Again,
    Consumed,
}

struct Lx {
    chars: Vec<char>,
    offs: Vec<usize>,
    pos: usize,
    dialect: Dialect,
    vars: HashMap<String, String>,
    out: Vec<Seg>,
    nest: u32,
    heredocs: Vec<Heredoc>,
    /// The segment being finished follows a `|`, so a PowerShell `foreach` is `ForEach-Object`, not the loop.
    after_pipe: bool,
    /// sh: the word being read is an argument or a redirection target, not a command name: `!(` there opens an
    /// extended glob, not a negated subshell.
    in_args: bool,
    /// sh: compound commands open around the segment being finished (`{`, `if`, `while`, `until`, `for`,
    /// `select`, `case`), for [`Seg::scoped`].
    compound: u32,
    /// sh: the segment being finished is inside `( )` or a pipeline, for [`Seg::scoped`].
    in_subshell: bool,
}

/// The words bash makes of one sh word by brace expansion ([`crate::brace`]), each still marked [`Word::brace`]. A
/// word whose braces it cannot expand exactly stays one word, marked computed: a quoted, escaped or substituted part
/// beside them (the text no longer shows which braces bash sees), or a form `brace::expand` does not take.
fn expand_braces(w: Word) -> Vec<Word> {
    if !w.brace {
        return vec![w];
    }
    match crate::brace::expand(&w.text) {
        Some(words) if words.len() == 1 && words[0] == w.text => vec![w],
        Some(words) if !w.quoted && !w.dynamic && !w.substituted => words
            .into_iter()
            .map(|text| Word {
                glob: w.glob && text.contains(['*', '?', '[']),
                text,
                ..w.clone()
            })
            .collect(),
        _ => vec![Word { dynamic: true, ..w }],
    }
}

/// sh: the command name is a pattern the shell expands (`/bin/r?`, `@(rm)`), so what runs is only known then. A
/// lone `[` (the test command) or a `[` without its `]` is no pattern.
fn sh_command_glob(seg: &Seg, w0: &Word) -> bool {
    let t = w0.text.as_str();
    seg.dialect == Dialect::Sh
        && (w0.extglob || (w0.glob && (t.contains(['*', '?']) || t.find('[').is_some_and(|i| t[i..].contains(']')))))
}

/// The sh keywords that open a compound command, and those that close one.
const SH_OPENERS: &[&str] = &["{", "if", "while", "until", "for", "select", "case"];
const SH_CLOSERS: &[&str] = &["}", "fi", "done", "esac"];

/// PowerShell: a statement that starts with this word is an expression, not a command: a number (`7`, `0x1F`,
/// `1.5e3`, `10kb`, `5d`) or a range (`1..5`). A word that only starts with a digit (`7z`) names a command.
fn ps_number(t: &str) -> bool {
    if !t.starts_with(|c: char| c.is_ascii_digit()) {
        return false;
    }
    if t.contains("..") {
        return true;
    }
    let lower = t.to_ascii_lowercase();
    let t = ["kb", "mb", "gb", "tb", "pb"]
        .iter()
        .find_map(|m| lower.strip_suffix(m))
        .unwrap_or(&lower);
    if let Some(hex) = t.strip_prefix("0x") {
        let hex = hex.trim_end_matches(['l', 'u', 'y', 's', 'n']);
        return !hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit());
    }
    let t = t.trim_end_matches(['d', 'l', 'u', 'y', 's', 'n']);
    !t.is_empty() && t.parse::<f64>().is_ok()
}

fn is_name(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_squote(c: char) -> bool {
    matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}')
}

fn is_dquote(c: char) -> bool {
    matches!(c, '"' | '\u{201C}' | '\u{201D}' | '\u{201E}')
}

/// The PowerShell text before a `(` names a member, so the `(` calls it: `$f.Delete`, `[IO.File]::Delete`,
/// `$x.$name`.
fn names_member(text: &str) -> bool {
    let rest = text.trim_end_matches(|c: char| c.is_alphanumeric() || c == '_');
    if rest.len() == text.len() {
        return false;
    }
    let rest = rest.strip_suffix('$').unwrap_or(rest);
    (rest.len() > 1 && rest.ends_with('.')) || rest.ends_with("::")
}

/// A PowerShell assignment to a member or a provider path, which can change a file:
/// `$f.IsReadOnly = $true`, `(Get-Item f).LastWriteTime = $d`, `${c:\f.txt} = 'x'`.
fn member_assignment(words: &[Word]) -> bool {
    let Some(w0) = words.first() else {
        return false;
    };
    if w0.first_quoted {
        return false;
    }
    let (lhs, inline) = match w0.text.split_once('=') {
        Some((l, _)) if !l.is_empty() && !l.ends_with(['!', '<', '>']) => (l, true),
        _ => (w0.text.as_str(), false),
    };
    let op = inline
        || words
            .get(1)
            .is_some_and(|w| !w.quoted && matches!(w.text.as_str(), "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "??="));
    if !op || !lhs.starts_with(['$', '(', '[']) {
        return false;
    }
    let lower = lhs.to_lowercase();
    let provider = lower.starts_with("${") && lower.contains(':') && !lower.starts_with("${env:");
    provider || lhs.contains('.')
}

/// A `NAME=value` word: the name and the value.
pub(crate) fn split_assignment(text: &str) -> Option<(String, String)> {
    let (name, value) = text.split_once('=')?;
    let name = name.strip_suffix('+').unwrap_or(name);
    is_name(name).then(|| (name.to_string(), value.to_string()))
}

/// Whether bash's arithmetic evaluation of `expr` may read data (SEC.c): a variable (its value is evaluated as an
/// expression in turn, and `a[$(cmd)]` there runs `cmd`), an expansion or a command substitution (its output is).
/// Literal numbers (`10`, `0x1F`, `16#ff`), operators and a plain `name=` assignment, which does not read the name,
/// stay clear.
pub(crate) fn arith_data(expr: &str) -> bool {
    let c: Vec<char> = expr.chars().collect();
    let mut i = 0;
    while i < c.len() {
        let ch = c[i];
        // `$#`, `$?`, `$$`, `$!` and a length `${#name}` are always numbers.
        if ch == '$' && matches!(c.get(i + 1), Some('#' | '?' | '$' | '!')) {
            i += 2;
            continue;
        }
        if ch == '$' && c.get(i + 1) == Some(&'{') && c.get(i + 2) == Some(&'#') {
            let mut j = i + 3;
            while c.get(j).is_some_and(|x| x.is_ascii_alphanumeric() || *x == '_') {
                j += 1;
            }
            if j > i + 3 && c.get(j) == Some(&'}') {
                i = j + 1;
                continue;
            }
        }
        if ch == '$' || ch == '`' {
            return true;
        }
        if ch.is_ascii_digit() {
            while i < c.len() && (c[i].is_ascii_alphanumeric() || matches!(c[i], '#' | '@' | '_')) {
                i += 1;
            }
            continue;
        }
        if ch.is_ascii_alphabetic() || ch == '_' {
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            let mut j = i;
            while c.get(j).is_some_and(|x| *x == ' ' || *x == '\t') {
                j += 1;
            }
            if c.get(j) == Some(&'=') && c.get(j + 1) != Some(&'=') {
                continue;
            }
            return true;
        }
        i += 1;
    }
    false
}

/// Whether a variable name with a subscript (`a[i]`, as a builtin assigns or tests it) has one that may read data
/// ([`arith_data`]); `a[@]`, `a[*]` and a name without one have none.
fn subscript_data(text: &str) -> bool {
    let Some(open) = text.find('[') else {
        return false;
    };
    let close = text.rfind(']').filter(|c| *c > open).unwrap_or(text.len());
    let sub = &text[open + 1..close];
    !matches!(sub, "@" | "*") && arith_data(sub)
}

/// Whether the inside of a `${...}` expansion is evaluated as arithmetic that may read data: a subscript (`${a[i]}`,
/// `${#a[i]}`), an offset or length (`${s:i}`, `${s:1:n}`), or an indirection (`${!r}`, whose value may name `a[i]`).
/// A `@P` transformation expands the value as a prompt, where `$(cmd)` runs. Listing names or keys (`${!p*}`,
/// `${!a[@]}`) and the `:-`, `:=`, `:?`, `:+` forms are not arithmetic.
fn param_data(inner: &str) -> bool {
    let (indirect, s) = match inner.strip_prefix('!') {
        Some(r) if !r.is_empty() => (true, r),
        _ => (false, inner),
    };
    let s = match s.strip_prefix('#') {
        Some(r) if !indirect && !r.is_empty() && !r.starts_with(['-', '=', '?', '+', '#', '%', ':', '/']) => r,
        _ => s,
    };
    let name_len = if s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        s.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(s.len())
    } else if s.starts_with(|c: char| c.is_ascii_digit()) {
        s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len())
    } else {
        s.chars().next().map_or(0, char::len_utf8)
    };
    let mut rest = &s[name_len..];
    let mut sub = None;
    if rest.starts_with('[') {
        let mut level = 0u32;
        let mut end = rest.len();
        for (i, ch) in rest.char_indices() {
            match ch {
                '[' => level += 1,
                ']' => {
                    level -= 1;
                    if level == 0 {
                        end = i;
                        break;
                    }
                }
                _ => {}
            }
        }
        sub = Some(&rest[1..end]);
        rest = rest.get(end + 1..).unwrap_or("");
    }
    if indirect {
        let lists = (sub.is_none() && matches!(rest, "*" | "@")) || (matches!(sub, Some("@" | "*")) && rest.is_empty());
        if !lists {
            return true;
        }
    }
    // `@P` expands the value as a prompt, where `$(cmd)` runs `cmd`.
    if rest == "@P" {
        return true;
    }
    if sub.is_some_and(|x| !matches!(x, "@" | "*") && arith_data(x)) {
        return true;
    }
    match rest.strip_prefix(':') {
        Some(r) if !r.starts_with(['-', '=', '?', '+']) => arith_data(r),
        _ => false,
    }
}

/// The comparisons whose sides `[[ ]]` evaluates as arithmetic (`[` and `test` compare integers without evaluating).
const ARITH_OPS: &[&str] = &["-eq", "-ne", "-lt", "-le", "-gt", "-ge"];

/// The builtins that assign or unset a variable named by an argument, whose subscript bash evaluates (`mapfile` and
/// `readarray` name the array they fill).
const NAME_BUILTINS: &[&str] = &[
    "read",
    "unset",
    "declare",
    "typeset",
    "local",
    "export",
    "readonly",
    "getopts",
    "mapfile",
    "readarray",
];

/// sh: the text of the arithmetic a simple command makes bash evaluate from data ([`Seg::arith`]), or `None`:
/// `[[ a -eq b ]]` (also when `(`, `&&` or `||` inside `[[ ]]` made the lexer split it), `let`, `declare -i` and
/// `-n` (an integer attribute makes every later assignment arithmetic, a reference may name `a[i]`), a subscript
/// that `read`, `unset`, `declare`, `mapfile`, `printf -v`, `wait -p`, `-v` or `-R` take, read as
/// [`subscript_data`]. A builtin that sets `PS4` from data counts too: `set -x` expands it as a prompt, where
/// `$(cmd)` runs. Quoting does not matter: `'let'` is still `let`, and `-v"a[i]"` still names `a[i]`.
fn segment_arith(words: &[Word]) -> Option<String> {
    // `builtin let`, `command -p read`, `time let`: the builtin after them runs the same.
    let skip = words
        .iter()
        .take_while(|w| matches!(w.text.as_str(), "builtin" | "command" | "time" | "-p" | "--"))
        .count();
    let words = &words[skip..];
    let w0 = words.first()?;
    let name = w0.text.as_str();
    // A word's text shows every expansion it holds (a variable the lexer knew is its value, which is read as well).
    let data = |w: &Word| arith_data(&w.text);
    let found = |w: &Word| Some(w.text.clone());
    if !matches!(name, "[" | "test") {
        for (k, w) in words.iter().enumerate() {
            if w.quoted || !ARITH_OPS.contains(&w.text.as_str()) {
                continue;
            }
            for side in [k.checked_sub(1), Some(k + 1)].into_iter().flatten() {
                if let Some(o) = words.get(side)
                    && !(!o.quoted && matches!(o.text.as_str(), "[[" | "]]" | "!" | "(" | ")"))
                    && data(o)
                {
                    return found(o);
                }
            }
        }
    }
    let tests = matches!(name, "[[" | "[" | "test" | "-v" | "-R") || words.last().is_some_and(|w| w.text == "]]");
    // The word after an option that names a variable (`-v`, `-R`, printf's `-v`, wait's `-p`), joined or separate.
    let named_by = |flag: &str| {
        words.iter().enumerate().find_map(|(k, w)| {
            if w.text == flag {
                return words.get(k + 1).cloned();
            }
            w.text.strip_prefix(flag).filter(|r| !r.is_empty()).map(|r| Word {
                text: r.to_string(),
                ..w.clone()
            })
        })
    };
    // A variable name the builtin takes: a subscript that may read data, or a name only known when it runs (it may
    // become `a[$(cmd)]`).
    let named = |text: &str| text.contains(['$', '`']) || (text.contains('[') && subscript_data(text));
    let sub = |w: &Word| named(&w.text) || w.text == "PS4";
    let flagged = match name {
        _ if tests => named_by("-v").filter(sub).or_else(|| named_by("-R").filter(sub)),
        "printf" => named_by("-v").filter(sub),
        "wait" => named_by("-p").filter(sub),
        "let" => words[1..].iter().find(|w| data(w)).cloned(),
        _ if NAME_BUILTINS.contains(&name) => words[1..].iter().find_map(|w| {
            let option = w.text.len() > 1 && w.text.starts_with(['-', '+']);
            if option {
                // `export -n` takes the export away; the others' `-i` and `-n` are the integer and reference
                // attributes.
                let declares = matches!(name, "declare" | "typeset" | "local" | "readonly");
                return (declares && w.text[1..].contains(['i', 'n'])).then(|| w.clone());
            }
            let (target, value) = w
                .text
                .split_once('=')
                .map_or((w.text.as_str(), None), |(n, v)| (n, Some(v)));
            let prompt = target == "PS4" && name != "unset" && value.is_none_or(|v| v.contains(['$', '`']));
            (named(target) || prompt).then(|| w.clone())
        }),
        _ => None,
    };
    flagged.map(|w| w.text)
}

const SH_LEAD_KEYWORDS: &[&str] = &[
    "!", "{", "}", "if", "then", "else", "elif", "fi", "do", "done", "while", "until", "esac",
];

const SH_STATEMENTS: &[&str] = &["for", "select", "case", "[[", "]]", "in"];

const PWSH_KEYWORDS: &[&str] = &[
    "if",
    "elseif",
    "else",
    "foreach",
    "for",
    "while",
    "do",
    "until",
    "switch",
    "try",
    "catch",
    "finally",
    "trap",
    "function",
    "filter",
    "param",
    "begin",
    "process",
    "end",
    "return",
    "throw",
    "exit",
    "break",
    "continue",
    "data",
    "dynamicparam",
    "class",
    "enum",
    "using",
    "workflow",
    "parallel",
    "sequence",
];

impl Lx {
    fn new(src: &str, dialect: Dialect, vars: HashMap<String, String>, nest: u32) -> Self {
        let mut chars = Vec::with_capacity(src.len());
        let mut offs = Vec::with_capacity(src.len() + 1);
        for (i, c) in src.char_indices() {
            chars.push(c);
            offs.push(i);
        }
        offs.push(src.len());
        Lx {
            chars,
            offs,
            pos: 0,
            dialect,
            vars,
            out: Vec::new(),
            nest,
            heredocs: Vec::new(),
            after_pipe: false,
            in_args: false,
            compound: 0,
            in_subshell: false,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, n: usize) -> Option<char> {
        self.chars.get(self.pos + n).copied()
    }

    fn bump(&mut self) {
        if self.pos < self.chars.len() {
            self.pos += 1;
        }
    }

    fn next_char(&mut self) -> Option<char> {
        let c = self.peek();
        self.bump();
        c
    }

    fn slice(&self, from: usize, to: usize) -> String {
        self.chars[from.min(self.chars.len())..to.min(self.chars.len())]
            .iter()
            .collect()
    }

    fn err(&self, message: &str) -> LexError {
        LexError::new(self.offs[self.pos.min(self.chars.len())], message)
    }

    fn rest_starts_with(&self, s: &str) -> bool {
        s.chars().enumerate().all(|(i, c)| self.peek_at(i) == Some(c))
    }

    fn skip_blanks(&mut self) {
        loop {
            match self.peek() {
                Some(' ' | '\t' | '\r') => self.bump(),
                Some('\\') if self.dialect == Dialect::Sh && self.peek_at(1) == Some('\n') => {
                    self.bump();
                    self.bump();
                }
                Some('\\')
                    if self.dialect == Dialect::Sh
                        && self.peek_at(1) == Some('\r')
                        && self.peek_at(2) == Some('\n') =>
                {
                    self.pos += 3;
                }
                Some('`') if self.dialect == Dialect::Pwsh && matches!(self.peek_at(1), Some('\n' | '\r')) => {
                    self.bump();
                    if self.peek() == Some('\r') {
                        self.bump();
                    }
                    if self.peek() == Some('\n') {
                        self.bump();
                    }
                }
                Some('^') if self.dialect == Dialect::Cmd && self.peek_at(1) == Some('\n') => {
                    self.bump();
                    self.bump();
                }
                _ => return,
            }
        }
    }

    fn skip_comment(&mut self) {
        while let Some(c) = self.peek() {
            if c == '\n' {
                return;
            }
            self.bump();
        }
    }

    fn skip_block_comment(&mut self) -> R<()> {
        self.pos += 2;
        loop {
            match self.peek() {
                None => return Err(self.err("unterminated block comment")),
                Some('#') if self.peek_at(1) == Some('>') => {
                    self.pos += 2;
                    return Ok(());
                }
                _ => self.bump(),
            }
        }
    }

    fn is_sep(&self, c: char) -> bool {
        match self.dialect {
            Dialect::Sh => matches!(c, ';' | '&' | '|' | '\n' | '(' | ')'),
            Dialect::Pwsh => matches!(c, ';' | '&' | '|' | '\n' | ')' | '}'),
            Dialect::Cmd => matches!(c, '&' | '|' | '\n' | '(' | ')'),
        }
    }

    fn enter(&mut self) -> R<()> {
        self.nest += 1;
        if self.nest > MAX_NEST {
            return Err(self.err("the command nests too deeply"));
        }
        Ok(())
    }

    /// Parses commands up to `term` (consumed) or the end of input.
    fn parse_list(&mut self, term: Option<char>, depth: u8, env: &mut Env) -> R<()> {
        // A nested list (`$( )`) counts its own compound commands.
        let outer = std::mem::take(&mut self.compound);
        let out = self.parse_list_in(term, depth, env);
        self.compound = outer;
        out
    }

    fn parse_list_in(&mut self, term: Option<char>, depth: u8, env: &mut Env) -> R<()> {
        let mut parens = 0u32;
        let mut piped = false;
        loop {
            self.skip_blanks();
            let Some(c) = self.peek() else {
                if term.is_some() {
                    return Err(self.err("a group or substitution is not closed"));
                }
                return Ok(());
            };
            if Some(c) == term && parens == 0 {
                self.bump();
                return Ok(());
            }
            match c {
                '\n' => {
                    self.bump();
                    self.read_heredocs()?;
                    continue;
                }
                ';' | '|' => {
                    self.bump();
                    continue;
                }
                '#' if self.dialect != Dialect::Cmd => {
                    self.skip_comment();
                    continue;
                }
                '<' if self.dialect == Dialect::Pwsh && self.peek_at(1) == Some('#') => {
                    self.skip_block_comment()?;
                    continue;
                }
                '(' if self.dialect != Dialect::Pwsh => {
                    // `(( expr ))` and `for (( ... ))`: arithmetic (SEC.c). The parentheses are still read as groups
                    // below, so a command inside them is checked as well.
                    if self.dialect == Dialect::Sh
                        && self.peek_at(1) == Some('(')
                        && let Some(body) = self.dparen_body()
                    {
                        self.arith_mark(&body, false, depth);
                    }
                    self.bump();
                    parens += 1;
                    continue;
                }
                ')' if self.dialect != Dialect::Pwsh => {
                    self.bump();
                    parens = parens.saturating_sub(1);
                    continue;
                }
                '&' if self.dialect == Dialect::Cmd => {
                    self.bump();
                    continue;
                }
                ')' | '}' if self.dialect == Dialect::Pwsh => {
                    self.bump();
                    continue;
                }
                _ => {}
            }
            let start = self.pos;
            let raw = self.parse_command(depth, env, term)?;
            let sep = self.read_sep();
            self.after_pipe = piped;
            self.in_subshell = parens > 0 || piped || sep == Sep::Pipe;
            self.finish(raw, sep, depth, env)?;
            piped = sep == Sep::Pipe;
            if self.pos == start {
                self.bump();
            }
        }
    }

    fn parse_command(&mut self, depth: u8, env: &Env, term: Option<char>) -> R<Raw> {
        let mut raw = Raw::default();
        loop {
            self.skip_blanks();
            let Some(c) = self.peek() else { break };
            if Some(c) == term {
                break;
            }
            if self.dialect == Dialect::Sh
                && c == '&'
                && self.peek_at(1) == Some('>')
                && let Some(r) = self.try_redirect(depth, env)?
            {
                raw.redirects.extend(r);
                continue;
            }
            if self.dialect == Dialect::Pwsh && c == '&' && self.peek_at(1) != Some('&') && raw.words.is_empty() {
                self.bump();
                raw.call = true;
                continue;
            }
            // `name()`, also after a keyword that opens a body (`{ f() ..`, `then f() ..`, SEC.c2).
            if self.dialect == Dialect::Sh
                && c == '('
                && raw.words.split_last().is_some_and(|(_, lead)| {
                    lead.iter()
                        .all(|w| !w.quoted && SH_LEAD_KEYWORDS.contains(&w.text.as_str()))
                })
                && raw.assigns.is_empty()
                && self.paren_pair_follows()
            {
                raw.funcdef = true;
                break;
            }
            if self.is_sep(c) {
                break;
            }
            if c == '#' && self.dialect != Dialect::Cmd {
                break;
            }
            if self.dialect == Dialect::Pwsh && c == '<' && self.peek_at(1) == Some('#') {
                self.skip_block_comment()?;
                continue;
            }
            if let Some(r) = self.try_redirect(depth, env)? {
                raw.redirects.extend(r);
                continue;
            }
            if self.dialect == Dialect::Pwsh
                && self.rest_starts_with("--%")
                && matches!(self.peek_at(3), None | Some(' ' | '\t' | '\r' | '\n'))
            {
                self.pos += 3;
                let start = self.pos;
                while let Some(c) = self.peek() {
                    if c == '\n' || c == '|' {
                        break;
                    }
                    self.bump();
                }
                let rest = self.slice(start, self.pos);
                raw.words.extend(rest.split_whitespace().map(Word::lit));
                continue;
            }
            let before = self.pos;
            self.in_args = !raw.words.is_empty();
            let words = self.read_word(depth, env)?;
            self.in_args = false;
            if self.pos == before {
                break;
            }
            for w in words {
                if self.dialect == Dialect::Sh
                    && raw.words.is_empty()
                    && !w.first_quoted
                    && let Some((k, v)) = split_assignment(&w.text)
                {
                    raw.assigns.push((k, v, w.dynamic));
                    continue;
                }
                raw.words.extend(expand_braces(w));
            }
        }
        Ok(raw)
    }

    /// `()` follows, possibly with blanks: the tail of a function definition `name ()`.
    fn paren_pair_follows(&mut self) -> bool {
        let mut i = 1;
        while matches!(self.peek_at(i), Some(' ' | '\t')) {
            i += 1;
        }
        if self.peek_at(i) == Some(')') {
            self.pos += i + 1;
            true
        } else {
            false
        }
    }

    fn read_sep(&mut self) -> Sep {
        self.skip_blanks();
        match self.peek() {
            None => Sep::End,
            Some(';') => {
                self.bump();
                while matches!(self.peek(), Some(';' | '&')) {
                    self.bump();
                }
                Sep::Seq
            }
            Some('&') => {
                self.bump();
                if self.peek() == Some('&') {
                    self.bump();
                    Sep::And
                } else if self.dialect == Dialect::Cmd {
                    Sep::Seq
                } else {
                    Sep::Background
                }
            }
            Some('|') => {
                self.bump();
                match self.peek() {
                    Some('|') => {
                        self.bump();
                        Sep::Or
                    }
                    Some('&') if self.dialect == Dialect::Sh => {
                        self.bump();
                        Sep::Pipe
                    }
                    _ => Sep::Pipe,
                }
            }
            _ => Sep::Seq,
        }
    }

    /// A redirection at the current position, with its target. `Ok(None)` when there is none; `Ok(Some(vec![]))`
    /// for a descriptor duplication or a here-string, which name no file.
    fn try_redirect(&mut self, depth: u8, env: &Env) -> R<Option<Vec<Redir>>> {
        let save = self.pos;
        let mut fd = String::new();
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() || (self.dialect == Dialect::Pwsh && c == '*' && fd.is_empty()) {
                fd.push(c);
                self.bump();
            } else {
                break;
            }
        }
        let to_stdout = fd.is_empty() || fd == "1" || fd == "*";
        let op = match self.peek() {
            Some('>') => {
                self.bump();
                match self.peek() {
                    Some('>') => {
                        self.bump();
                        RedirOp::Append
                    }
                    Some('|') if self.dialect == Dialect::Sh => {
                        self.bump();
                        RedirOp::Write
                    }
                    Some('&') => {
                        self.bump();
                        if matches!(self.peek(), Some(c) if c.is_ascii_digit() || c == '-') {
                            while matches!(self.peek(), Some(c) if c.is_ascii_digit() || c == '-') {
                                self.bump();
                            }
                            return Ok(Some(Vec::new()));
                        }
                        RedirOp::Write
                    }
                    Some('(') if self.dialect == Dialect::Sh && fd.is_empty() => {
                        self.pos = save;
                        return Ok(None);
                    }
                    _ => RedirOp::Write,
                }
            }
            Some('<') => {
                if self.dialect == Dialect::Sh && fd.is_empty() && self.peek_at(1) == Some('(') {
                    self.pos = save;
                    return Ok(None);
                }
                self.bump();
                match self.peek() {
                    Some('<') if self.dialect == Dialect::Sh => {
                        self.bump();
                        if self.peek() == Some('<') {
                            self.bump();
                            // A here-string: its word is data, though its substitutions run.
                            self.skip_blanks();
                            let _ = self.read_word(depth, env)?;
                            return Ok(Some(Vec::new()));
                        }
                        let strip_tabs = if self.peek() == Some('-') {
                            self.bump();
                            true
                        } else {
                            false
                        };
                        self.skip_blanks();
                        let words = self.read_word(depth, env)?;
                        let Some(delim) = words.into_iter().next() else {
                            return Err(self.err("a here-document has no delimiter"));
                        };
                        self.heredocs.push(Heredoc {
                            delim: delim.text,
                            strip_tabs,
                            expand: !delim.quoted,
                            depth,
                            env: env.clone(),
                        });
                        return Ok(Some(Vec::new()));
                    }
                    Some('>') => {
                        self.bump();
                        RedirOp::ReadWrite
                    }
                    Some('&') => {
                        self.bump();
                        while matches!(self.peek(), Some(c) if c.is_ascii_digit() || c == '-') {
                            self.bump();
                        }
                        return Ok(Some(Vec::new()));
                    }
                    _ => RedirOp::Read,
                }
            }
            Some('&') if self.dialect == Dialect::Sh && fd.is_empty() && self.peek_at(1) == Some('>') => {
                self.pos += 2;
                if self.peek() == Some('>') {
                    self.bump();
                    RedirOp::Append
                } else {
                    RedirOp::Write
                }
            }
            _ => {
                self.pos = save;
                return Ok(None);
            }
        };
        let stdout = to_stdout && op != RedirOp::Read;
        self.skip_blanks();
        let in_args = std::mem::replace(&mut self.in_args, true);
        let words = self.read_word(depth, env);
        self.in_args = in_args;
        let Some(target) = words?.into_iter().next() else {
            return Err(self.err("a redirection has no target"));
        };
        // A target that expands to several words is an error in bash, which then writes nothing: computed here.
        let target = match expand_braces(target.clone()).as_slice() {
            [one] => one.clone(),
            _ => Word {
                dynamic: true,
                ..target
            },
        };
        Ok(Some(vec![Redir { op, stdout, target }]))
    }

    fn read_word(&mut self, depth: u8, env: &Env) -> R<Vec<Word>> {
        match self.dialect {
            Dialect::Sh => self.read_word_sh(depth, env),
            Dialect::Pwsh => self.read_word_pwsh(depth, env),
            Dialect::Cmd => Ok(self.read_word_cmd()),
        }
    }

    // ---- sh ---------------------------------------------------------------------------------------------------

    fn read_word_sh(&mut self, depth: u8, env: &Env) -> R<Vec<Word>> {
        let mut wb = WordBuf::default();
        // The last character read is an unquoted `?`, `*`, `+`, `@` or `!`: a `(` after it opens an extended glob.
        let mut glob_opener = false;
        while let Some(c) = self.peek() {
            let opener = std::mem::take(&mut glob_opener);
            match c {
                ' ' | '\t' | '\r' | '\n' | ';' | '&' | '|' | ')' => break,
                '(' => {
                    // An array assignment `a=(1 2)` keeps its parentheses in the word.
                    let text = &wb.cur.text;
                    if let Some(name) = text.strip_suffix('=')
                        && is_name(name.strip_suffix('+').unwrap_or(name))
                    {
                        self.read_array_value(&mut wb, depth, env)?;
                        continue;
                    }
                    // An extended glob (`@(..)`, `x/+(.)`, `!(keep)` as an argument), which bash reads as one word
                    // with `extglob` set and refuses without it. A command that starts with `!(` is a negated
                    // subshell instead.
                    if opener && (wb.cur.text != "!" || self.in_args) {
                        self.read_extglob(&mut wb)?;
                        continue;
                    }
                    break;
                }
                '<' | '>' => {
                    if !wb.started && self.peek_at(1) == Some('(') {
                        self.pos += 2;
                        self.nested_list(')', depth + 1, env)?;
                        wb.cur.dynamic = true;
                        wb.push_str(if c == '<' { "<(...)" } else { ">(...)" });
                        continue;
                    }
                    break;
                }
                '\\' => {
                    self.bump();
                    match self.peek() {
                        None => wb.push_char('\\'),
                        Some('\n') => self.bump(),
                        Some(x) => {
                            self.bump();
                            wb.cur.quoted = true;
                            wb.push_char(x);
                        }
                    }
                }
                '\'' => {
                    self.bump();
                    wb.mark_quoted();
                    loop {
                        match self.next_char() {
                            None => return Err(self.err("a single quote is not closed")),
                            Some('\'') => break,
                            Some(x) => wb.push_char(x),
                        }
                    }
                }
                '"' => {
                    self.bump();
                    wb.mark_quoted();
                    self.read_dquote_sh(&mut wb, depth, env)?;
                }
                '$' => self.read_dollar_sh(&mut wb, false, depth, env)?,
                '`' => self.read_backtick(&mut wb, depth, env)?,
                '*' | '?' | '[' => {
                    self.bump();
                    wb.cur.glob = true;
                    wb.push_char(c);
                    glob_opener = c != '[';
                }
                _ => {
                    self.bump();
                    wb.cur.brace |= c == '{';
                    wb.push_char(c);
                    glob_opener = matches!(c, '+' | '@' | '!');
                }
            }
        }
        Ok(wb.finish())
    }

    /// The body of an extended glob, from its `(` to the matching `)`, into the word.
    fn read_extglob(&mut self, wb: &mut WordBuf) -> R<()> {
        let mut level = 0u32;
        loop {
            let Some(x) = self.next_char() else {
                return Err(self.err("an extended glob is not closed"));
            };
            wb.push_char(x);
            match x {
                '\\' => {
                    if let Some(y) = self.next_char() {
                        wb.push_char(y);
                    }
                }
                '(' => level += 1,
                ')' => {
                    level -= 1;
                    if level == 0 {
                        break;
                    }
                }
                _ => {}
            }
        }
        wb.cur.extglob = true;
        wb.cur.glob = true;
        Ok(())
    }

    fn read_dquote_sh(&mut self, wb: &mut WordBuf, depth: u8, env: &Env) -> R<()> {
        loop {
            match self.peek() {
                None => return Err(self.err("a double quote is not closed")),
                Some('"') => {
                    self.bump();
                    return Ok(());
                }
                Some('\\') => {
                    self.bump();
                    match self.peek() {
                        Some(x @ ('$' | '`' | '"' | '\\')) => {
                            self.bump();
                            wb.push_char(x);
                        }
                        Some('\n') => self.bump(),
                        Some(_) => wb.push_char('\\'),
                        None => return Err(self.err("a double quote is not closed")),
                    }
                }
                Some('$') => self.read_dollar_sh(wb, true, depth, env)?,
                Some('`') => self.read_backtick(wb, depth, env)?,
                Some(x) => {
                    self.bump();
                    wb.push_char(x);
                }
            }
        }
    }

    fn substitute(&self, wb: &mut WordBuf, name: &str, quoted: bool, written: &str) {
        match self.vars.get(name) {
            Some(value) if quoted => {
                wb.cur.substituted = true;
                wb.push_str(value);
            }
            Some(value) => wb.split_value(value),
            None => {
                wb.cur.dynamic = true;
                wb.push_str(written);
            }
        }
    }

    fn read_dollar_sh(&mut self, wb: &mut WordBuf, quoted: bool, depth: u8, env: &Env) -> R<()> {
        let start = self.pos;
        self.bump();
        match self.peek() {
            Some('(') => {
                if self.peek_at(1) == Some('(') {
                    let open = self.pos;
                    let emitted = self.out.len();
                    self.pos += 2;
                    if self.read_arith(depth, env)? {
                        let body = self.slice(open + 2, self.pos - 2);
                        self.arith_mark(&body, false, depth);
                    } else {
                        // `$((cmd) )`: not closed by `))`, so bash reads a command substitution that starts with a
                        // subshell (SEC.c), whose commands run.
                        self.out.truncate(emitted);
                        self.pos = open + 1;
                        self.nested_list(')', depth + 1, env)?;
                    }
                } else {
                    self.bump();
                    self.nested_list(')', depth + 1, env)?;
                }
                wb.cur.dynamic = true;
                let text = self.slice(start, self.pos);
                wb.push_str(&text);
            }
            // `$[ expr ]`: bash's older arithmetic expansion (SEC.c). Unclosed, it is the text `$[`.
            Some('[') if self.dialect == Dialect::Sh => {
                let emitted = self.out.len();
                self.bump();
                let body = self.pos;
                let mut level = 1u32;
                let mut scratch = WordBuf::default();
                let closed = loop {
                    match self.peek() {
                        None => break false,
                        Some('[') => {
                            self.bump();
                            level += 1;
                        }
                        Some(']') => {
                            self.bump();
                            level -= 1;
                            if level == 0 {
                                break true;
                            }
                        }
                        Some('$') => self.read_dollar_sh(&mut scratch, true, depth, env)?,
                        Some('`') => self.read_backtick(&mut scratch, depth, env)?,
                        Some(_) => self.bump(),
                    }
                };
                if closed {
                    let inner = self.slice(body, self.pos - 1);
                    self.arith_mark(&inner, false, depth);
                    wb.cur.dynamic = true;
                    wb.push_str(&self.slice(start, self.pos));
                } else {
                    self.out.truncate(emitted);
                    self.pos = start + 1;
                    wb.push_char('$');
                }
            }
            Some('{') => {
                self.bump();
                let inner_start = self.pos;
                self.read_braced(depth, env)?;
                let inner = self.slice(inner_start, self.pos.saturating_sub(1));
                let written = self.slice(start, self.pos);
                if param_data(&inner) {
                    self.arith_mark(&written, true, depth);
                }
                if is_name(&inner) || (inner.len() == 1 && inner.chars().all(|c| c.is_ascii_digit())) {
                    self.substitute(wb, &inner, quoted, &written);
                } else {
                    wb.cur.dynamic = true;
                    wb.push_str(&written);
                }
            }
            Some('\'') if !quoted => {
                self.bump();
                wb.mark_quoted();
                self.read_ansi_c(wb)?;
            }
            Some('"') if !quoted => {
                self.bump();
                wb.mark_quoted();
                self.read_dquote_sh(wb, depth, env)?;
            }
            Some(c) if c.is_ascii_alphabetic() || c == '_' => {
                let name_start = self.pos;
                while matches!(self.peek(), Some(x) if x.is_ascii_alphanumeric() || x == '_') {
                    self.bump();
                }
                let name = self.slice(name_start, self.pos);
                let written = self.slice(start, self.pos);
                self.substitute(wb, &name, quoted, &written);
            }
            Some(c) if c.is_ascii_digit() || "@*#?$!-".contains(c) => {
                self.bump();
                let written = self.slice(start, self.pos);
                self.substitute(wb, &c.to_string(), quoted, &written);
            }
            _ => wb.push_char('$'),
        }
        Ok(())
    }

    fn read_ansi_c(&mut self, wb: &mut WordBuf) -> R<()> {
        loop {
            match self.next_char() {
                None => return Err(self.err("a single quote is not closed")),
                Some('\'') => return Ok(()),
                Some('\\') => {
                    let Some(e) = self.next_char() else {
                        return Err(self.err("a single quote is not closed"));
                    };
                    match e {
                        'n' => wb.push_char('\n'),
                        't' => wb.push_char('\t'),
                        'r' => wb.push_char('\r'),
                        'a' => wb.push_char('\u{7}'),
                        'b' => wb.push_char('\u{8}'),
                        'e' | 'E' => wb.push_char('\u{1b}'),
                        'f' => wb.push_char('\u{c}'),
                        'v' => wb.push_char('\u{b}'),
                        'x' | 'u' | 'U' => {
                            let max = match e {
                                'x' => 2,
                                'u' => 4,
                                _ => 8,
                            };
                            let mut digits = String::new();
                            while digits.len() < max && matches!(self.peek(), Some(h) if h.is_ascii_hexdigit()) {
                                digits.push(self.next_char().unwrap_or('0'));
                            }
                            match u32::from_str_radix(&digits, 16).ok().and_then(char::from_u32) {
                                Some(ch) => wb.push_char(ch),
                                None => wb.push_str(&format!("\\{e}{digits}")),
                            }
                        }
                        '0'..='7' => {
                            let mut digits = e.to_string();
                            while digits.len() < 3 && matches!(self.peek(), Some('0'..='7')) {
                                digits.push(self.next_char().unwrap_or('0'));
                            }
                            let value = u32::from_str_radix(&digits, 8).unwrap_or(0);
                            wb.push_char(char::from_u32(value).unwrap_or('\0'));
                        }
                        other => wb.push_char(other),
                    }
                }
                Some(x) => wb.push_char(x),
            }
        }
    }

    /// The value of an array assignment `a=( ... )`, from its `(` through the matching `)`, kept as written in the
    /// word. Its expansions and command substitutions run (SEC.c: they were not read before), and a key `[k]=` of an
    /// indexed array is arithmetic ([`Seg::arith`]).
    fn read_array_value(&mut self, wb: &mut WordBuf, depth: u8, env: &Env) -> R<()> {
        let mut level = 0u32;
        let mut scratch = WordBuf::default();
        let mut element_start = true;
        loop {
            let Some(x) = self.peek() else {
                return Err(self.err("an array assignment is not closed"));
            };
            let from = self.pos;
            let mut next_starts = false;
            match x {
                '(' => {
                    self.bump();
                    level += 1;
                    next_starts = true;
                }
                ')' => {
                    self.bump();
                    level = level.saturating_sub(1);
                    if level == 0 {
                        wb.push_char(')');
                        return Ok(());
                    }
                }
                ' ' | '\t' | '\r' | '\n' => {
                    self.bump();
                    next_starts = true;
                }
                '[' if element_start => {
                    self.bump();
                    let key_from = self.pos;
                    let mut inner = 1u32;
                    while let Some(k) = self.peek() {
                        match k {
                            '[' => inner += 1,
                            ']' => {
                                inner -= 1;
                                if inner == 0 {
                                    break;
                                }
                            }
                            '$' => {
                                self.read_dollar_sh(&mut scratch, true, depth, env)?;
                                continue;
                            }
                            '`' => {
                                self.read_backtick(&mut scratch, depth, env)?;
                                continue;
                            }
                            _ => {}
                        }
                        self.bump();
                    }
                    let key = self.slice(key_from, self.pos);
                    self.bump();
                    if self.peek() == Some('=') || self.rest_starts_with("+=") {
                        self.arith_mark(&key, false, depth);
                    }
                }
                '\'' => {
                    self.bump();
                    loop {
                        match self.next_char() {
                            None => return Err(self.err("a single quote is not closed")),
                            Some('\'') => break,
                            Some(_) => {}
                        }
                    }
                }
                '"' => {
                    self.bump();
                    self.read_dquote_sh(&mut scratch, depth, env)?;
                }
                '$' => {
                    self.read_dollar_sh(&mut scratch, false, depth, env)?;
                    wb.cur.dynamic = true;
                }
                '`' => {
                    self.read_backtick(&mut scratch, depth, env)?;
                    wb.cur.dynamic = true;
                }
                // `<(cmd)` and `>(cmd)`: a process substitution, whose commands run.
                '<' | '>' if self.peek_at(1) == Some('(') => {
                    self.pos += 2;
                    self.nested_list(')', depth + 1, env)?;
                    wb.cur.dynamic = true;
                }
                '\\' => {
                    self.bump();
                    self.bump();
                }
                _ => self.bump(),
            }
            element_start = next_starts;
            let text = self.slice(from, self.pos);
            wb.push_str(&text);
        }
    }

    /// The body of `$(( ))`, after the opening `$((`; substitutions inside it run. True when it closes with `))`,
    /// false when its last two parentheses are apart (`$((cmd) )`, which bash reads as a command substitution).
    fn read_arith(&mut self, depth: u8, env: &Env) -> R<bool> {
        let mut level = 2u32;
        let mut scratch = WordBuf::default();
        let mut inner_close = usize::MAX;
        loop {
            match self.peek() {
                None => return Err(self.err("an arithmetic expansion is not closed")),
                Some('(') => {
                    self.bump();
                    level += 1;
                }
                Some(')') => {
                    self.bump();
                    level -= 1;
                    if level == 1 {
                        inner_close = self.pos;
                    }
                    if level == 0 {
                        return Ok(inner_close == self.pos - 1);
                    }
                }
                Some('$') => self.read_dollar_sh(&mut scratch, true, depth, env)?,
                Some('`') => self.read_backtick(&mut scratch, depth, env)?,
                Some(_) => self.bump(),
            }
        }
    }

    /// The body of `${ }`, after the opening brace, through the closing one.
    fn read_braced(&mut self, depth: u8, env: &Env) -> R<()> {
        let mut level = 1u32;
        let mut scratch = WordBuf::default();
        loop {
            match self.peek() {
                None => return Err(self.err("a parameter expansion is not closed")),
                Some('{') => {
                    self.bump();
                    level += 1;
                }
                Some('}') => {
                    self.bump();
                    level -= 1;
                    if level == 0 {
                        return Ok(());
                    }
                }
                Some('\\') => {
                    self.bump();
                    self.bump();
                }
                Some('\'') => {
                    self.bump();
                    loop {
                        match self.next_char() {
                            None => return Err(self.err("a single quote is not closed")),
                            Some('\'') => break,
                            Some(_) => {}
                        }
                    }
                }
                Some('"') => {
                    self.bump();
                    self.read_dquote_sh(&mut scratch, depth, env)?;
                }
                Some('$') => self.read_dollar_sh(&mut scratch, true, depth, env)?,
                Some('`') => self.read_backtick(&mut scratch, depth, env)?,
                Some(_) => self.bump(),
            }
        }
    }

    fn read_backtick(&mut self, wb: &mut WordBuf, depth: u8, env: &Env) -> R<()> {
        let start = self.pos;
        self.bump();
        let mut content = String::new();
        loop {
            match self.next_char() {
                None => return Err(self.err("a backquote is not closed")),
                Some('`') => break,
                Some('\\') => match self.peek() {
                    Some(x @ ('`' | '\\' | '$')) => {
                        self.bump();
                        content.push(x);
                    }
                    Some(_) => content.push('\\'),
                    None => return Err(self.err("a backquote is not closed")),
                },
                Some(x) => content.push(x),
            }
        }
        self.nested_string(&content, Dialect::Sh, depth + 1, env.clone(), self.vars.clone())?;
        wb.cur.dynamic = true;
        let text = self.slice(start, self.pos);
        wb.push_str(&text);
        Ok(())
    }

    // ---- PowerShell -------------------------------------------------------------------------------------------

    fn read_word_pwsh(&mut self, depth: u8, env: &Env) -> R<Vec<Word>> {
        let mut wb = WordBuf::default();
        while let Some(c) = self.peek() {
            match c {
                ' ' | '\t' | '\r' | '\n' | ';' | '|' | ')' | '}' | '&' | '>' | '<' => break,
                '(' => {
                    if names_member(&wb.cur.text) {
                        wb.cur.invokes = true;
                    }
                    self.bump();
                    self.group(')', depth, env)?;
                    wb.cur.dynamic = true;
                    wb.push_str("(...)");
                }
                '{' => {
                    self.bump();
                    self.group('}', depth, env)?;
                    if !wb.started {
                        wb.cur.block = true;
                    }
                    wb.push_str("{...}");
                }
                '$' => self.read_dollar_pwsh(&mut wb, depth, env)?,
                '@' => match self.peek_at(1) {
                    Some('(') => {
                        self.pos += 2;
                        self.nested_list(')', depth + 1, env)?;
                        wb.cur.dynamic = true;
                        wb.push_str("@(...)");
                    }
                    Some('{') => {
                        self.pos += 2;
                        self.group('}', depth, env)?;
                        wb.cur.dynamic = true;
                        wb.push_str("@{...}");
                    }
                    Some(q) if (is_dquote(q) || is_squote(q)) && self.herestring_opens() => {
                        self.read_herestring(&mut wb, is_dquote(q), depth, env)?;
                    }
                    Some(x) if x.is_alphanumeric() || x == '_' => {
                        let start = self.pos;
                        self.bump();
                        while matches!(self.peek(), Some(y) if y.is_alphanumeric() || y == '_') {
                            self.bump();
                        }
                        wb.cur.dynamic = true;
                        let text = self.slice(start, self.pos);
                        wb.push_str(&text);
                    }
                    _ => {
                        self.bump();
                        wb.push_char('@');
                    }
                },
                q if is_squote(q) => {
                    self.bump();
                    wb.mark_quoted();
                    loop {
                        match self.next_char() {
                            None => return Err(self.err("a single quote is not closed")),
                            Some(x) if is_squote(x) => {
                                if matches!(self.peek(), Some(y) if is_squote(y)) {
                                    self.bump();
                                    wb.push_char(x);
                                } else {
                                    break;
                                }
                            }
                            Some(x) => wb.push_char(x),
                        }
                    }
                }
                q if is_dquote(q) => {
                    self.bump();
                    wb.mark_quoted();
                    self.read_dquote_pwsh(&mut wb, depth, env)?;
                }
                '`' => {
                    self.bump();
                    match self.next_char() {
                        None => {}
                        Some('\n') => break,
                        Some('\r') => {
                            if self.peek() == Some('\n') {
                                self.bump();
                            }
                            break;
                        }
                        Some(x) => {
                            wb.cur.quoted = true;
                            wb.push_char(pwsh_escape(x));
                        }
                    }
                }
                '[' if !wb.started => {
                    let mut level = 0u32;
                    while let Some(x) = self.next_char() {
                        wb.push_char(x);
                        match x {
                            '[' => level += 1,
                            ']' => {
                                level -= 1;
                                if level == 0 {
                                    break;
                                }
                            }
                            '\n' => return Err(self.err("a type literal is not closed")),
                            _ => {}
                        }
                    }
                }
                '*' | '?' | '[' => {
                    self.bump();
                    wb.cur.glob = true;
                    wb.push_char(c);
                }
                '#' if !wb.started => break,
                _ => {
                    self.bump();
                    wb.push_char(c);
                }
            }
        }
        Ok(wb.finish())
    }

    /// `@"` or `@'` followed by the end of the line: a here-string.
    fn herestring_opens(&self) -> bool {
        let mut i = 2;
        while matches!(self.peek_at(i), Some(' ' | '\t')) {
            i += 1;
        }
        matches!(self.peek_at(i), Some('\n' | '\r'))
    }

    fn read_herestring(&mut self, wb: &mut WordBuf, expand: bool, depth: u8, env: &Env) -> R<()> {
        self.pos += 2;
        while matches!(self.peek(), Some(' ' | '\t' | '\r')) {
            self.bump();
        }
        self.bump();
        wb.mark_quoted();
        let start = self.pos;
        loop {
            let line_start = self.pos;
            if self.peek().is_none() {
                return Err(self.err("a here-string is not closed"));
            }
            let at_close = matches!(self.peek(), Some(q) if (expand && is_dquote(q)) || (!expand && is_squote(q)))
                && self.peek_at(1) == Some('@');
            if at_close {
                let body = self.slice(start, line_start);
                self.pos += 2;
                if expand {
                    self.scan_expansions(&body, Dialect::Pwsh, depth, env)?;
                }
                wb.push_str(body.trim_end_matches(['\n', '\r']));
                return Ok(());
            }
            while let Some(c) = self.next_char() {
                if c == '\n' {
                    break;
                }
            }
        }
    }

    fn read_dquote_pwsh(&mut self, wb: &mut WordBuf, depth: u8, env: &Env) -> R<()> {
        loop {
            match self.peek() {
                None => return Err(self.err("a double quote is not closed")),
                Some(q) if is_dquote(q) => {
                    self.bump();
                    if matches!(self.peek(), Some(r) if is_dquote(r)) {
                        self.bump();
                        wb.push_char('"');
                    } else {
                        return Ok(());
                    }
                }
                Some('`') => {
                    self.bump();
                    match self.next_char() {
                        None => return Err(self.err("a double quote is not closed")),
                        Some(x) => wb.push_char(pwsh_escape(x)),
                    }
                }
                Some('$') => self.read_dollar_pwsh(wb, depth, env)?,
                Some(x) => {
                    self.bump();
                    wb.push_char(x);
                }
            }
        }
    }

    fn read_dollar_pwsh(&mut self, wb: &mut WordBuf, depth: u8, env: &Env) -> R<()> {
        let start = self.pos;
        self.bump();
        match self.peek() {
            Some('(') => {
                self.bump();
                self.nested_list(')', depth + 1, env)?;
                wb.cur.dynamic = true;
                let text = self.slice(start, self.pos);
                wb.push_str(&text);
            }
            Some('{') => {
                self.bump();
                let name_start = self.pos;
                loop {
                    match self.next_char() {
                        None => return Err(self.err("a variable name is not closed")),
                        Some('}') => break,
                        Some('`') => self.bump(),
                        Some(_) => {}
                    }
                }
                let name = self.slice(name_start, self.pos - 1);
                let written = self.slice(start, self.pos);
                self.pwsh_var(wb, &name, &written);
            }
            Some(c) if c.is_alphanumeric() || c == '_' || c == '?' || c == '^' || c == '$' => {
                let name_start = self.pos;
                if matches!(c, '?' | '^' | '$') {
                    self.bump();
                } else {
                    while matches!(self.peek(), Some(x) if x.is_alphanumeric() || x == '_' || x == ':') {
                        // A drive-qualified name such as `env:X`; a trailing `:` is not part of it.
                        if self.peek() == Some(':')
                            && !matches!(self.peek_at(1), Some(y) if y.is_alphanumeric() || y == '_')
                        {
                            break;
                        }
                        self.bump();
                    }
                }
                let name = self.slice(name_start, self.pos);
                let written = self.slice(start, self.pos);
                self.pwsh_var(wb, &name, &written);
            }
            _ => wb.push_char('$'),
        }
        Ok(())
    }

    fn pwsh_var(&self, wb: &mut WordBuf, name: &str, written: &str) {
        let lower = name.to_lowercase();
        if matches!(lower.as_str(), "true" | "false" | "null") {
            wb.push_str(written);
            return;
        }
        match self.vars.get(&lower) {
            Some(v) => wb.push_str(v),
            None => {
                wb.cur.dynamic = true;
                wb.push_str(written);
            }
        }
    }

    /// A PowerShell `( )`, `{ }` or `@{ }` body: lexed as nested segments at the same depth.
    fn group(&mut self, term: char, depth: u8, env: &Env) -> R<()> {
        self.enter()?;
        let mut inner = env.clone();
        self.parse_list(Some(term), depth, &mut inner)?;
        self.nest -= 1;
        Ok(())
    }

    // ---- cmd --------------------------------------------------------------------------------------------------

    fn read_word_cmd(&mut self) -> Vec<Word> {
        let mut wb = WordBuf::default();
        while let Some(c) = self.peek() {
            match c {
                ' ' | '\t' | '\r' | '\n' | '&' | '|' | '(' | ')' | '<' | '>' => break,
                '^' => {
                    self.bump();
                    if let Some(x) = self.next_char()
                        && x != '\n'
                    {
                        wb.cur.quoted = true;
                        wb.push_char(x);
                    }
                }
                '"' => {
                    self.bump();
                    wb.mark_quoted();
                    while let Some(x) = self.next_char() {
                        if x == '"' {
                            break;
                        }
                        wb.push_char(x);
                    }
                }
                '%' => {
                    let start = self.pos;
                    self.bump();
                    let mut j = 0;
                    while matches!(self.peek_at(j), Some(x) if x != '%' && !x.is_whitespace()) {
                        j += 1;
                    }
                    if j > 0 && self.peek_at(j) == Some('%') {
                        self.pos += j + 1;
                        wb.cur.dynamic = true;
                        let text = self.slice(start, self.pos);
                        wb.push_str(&text);
                    } else if matches!(self.peek(), Some(x) if x.is_ascii_digit() || x == '~' || x == '*') {
                        while matches!(self.peek(), Some(x) if !x.is_whitespace() && !"&|<>()".contains(x)) {
                            self.bump();
                        }
                        wb.cur.dynamic = true;
                        let text = self.slice(start, self.pos);
                        wb.push_str(&text);
                    } else {
                        wb.push_char('%');
                    }
                }
                '*' | '?' => {
                    self.bump();
                    wb.cur.glob = true;
                    wb.push_char(c);
                }
                // `!X!`: a variable cmd expands when delayed expansion is on (`/v:on`, or the registry), so it is
                // taken as one (SEC.d).
                '!' => {
                    let start = self.pos;
                    self.bump();
                    let mut j = 0;
                    while matches!(self.peek_at(j), Some(x) if x != '!' && !x.is_whitespace()) {
                        j += 1;
                    }
                    if j > 0 && self.peek_at(j) == Some('!') {
                        self.pos += j + 1;
                        wb.cur.dynamic = true;
                        let text = self.slice(start, self.pos);
                        wb.push_str(&text);
                    } else {
                        wb.push_char('!');
                    }
                }
                _ => {
                    self.bump();
                    wb.push_char(c);
                }
            }
        }
        wb.finish()
    }

    // ---- nesting ----------------------------------------------------------------------------------------------

    /// A marker segment ([`Seg::arith`]) before the command being read, when bash evaluates `text` as arithmetic
    /// that may read data ([`arith_data`] or `data`).
    fn arith_mark(&mut self, text: &str, data: bool, depth: u8) {
        if data || arith_data(text) {
            self.out.push(Seg {
                depth,
                dialect: Dialect::Sh,
                arith: Some(text.to_string()),
                scoped: self.compound > 0 || self.in_subshell,
                ..Seg::default()
            });
        }
    }

    /// The body of a `((` at the current position (an arithmetic command, or `for ((`), through its balanced
    /// closing parentheses, without moving: `None` when it is not closed. bash reads `((x); y)` as subshells; it
    /// is read as arithmetic here too, which only adds a check.
    fn dparen_body(&self) -> Option<String> {
        let mut level = 0u32;
        let mut i = self.pos;
        let mut quote: Option<char> = None;
        while let Some(&c) = self.chars.get(i) {
            i += 1;
            if let Some(q) = quote {
                if c == q {
                    quote = None;
                }
                continue;
            }
            match c {
                '\'' | '"' => quote = Some(c),
                '\\' => i += 1,
                '(' => level += 1,
                ')' => {
                    level -= 1;
                    if level == 0 {
                        return Some(
                            self.chars[self.pos + 2..i.saturating_sub(2).max(self.pos + 2)]
                                .iter()
                                .collect(),
                        );
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// A same-stream substitution (`$( )`, `<( )`, `@( )`): its commands are one level deeper.
    fn nested_list(&mut self, term: char, depth: u8, env: &Env) -> R<()> {
        if depth > MAX_DEPTH {
            return Err(self.err("the command nests deeper than 3 levels"));
        }
        self.enter()?;
        let mut inner = env.clone();
        self.parse_list(Some(term), depth, &mut inner)?;
        self.nest -= 1;
        Ok(())
    }

    /// A string that runs as a command (`sh -c`, backticks, `eval`): lexed on its own, one level deeper.
    fn nested_string(
        &mut self,
        src: &str,
        dialect: Dialect,
        depth: u8,
        env: Env,
        vars: HashMap<String, String>,
    ) -> R<()> {
        if depth > MAX_DEPTH {
            return Err(self.err("the command nests deeper than 3 levels"));
        }
        if self.nest + 1 > MAX_NEST {
            return Err(self.err("the command nests too deeply"));
        }
        let segs = lex_str(src, dialect, depth, env, vars, self.nest + 1)
            .map_err(|e| LexError::new(self.offs[self.pos.min(self.chars.len())], e.message))?;
        self.out.extend(segs);
        Ok(())
    }

    /// Runs the substitutions of an expanding here-document or here-string body.
    fn scan_expansions(&mut self, body: &str, dialect: Dialect, depth: u8, env: &Env) -> R<()> {
        let mut sub = Lx::new(body, dialect, self.vars.clone(), self.nest);
        let mut scratch = WordBuf::default();
        while let Some(c) = sub.peek() {
            match (c, dialect) {
                ('\\', Dialect::Sh) | ('`', Dialect::Pwsh) => {
                    sub.bump();
                    sub.bump();
                }
                ('$', Dialect::Sh) => sub.read_dollar_sh(&mut scratch, true, depth, env)?,
                ('`', Dialect::Sh) => sub.read_backtick(&mut scratch, depth, env)?,
                ('$', _) => sub.read_dollar_pwsh(&mut scratch, depth, env)?,
                _ => sub.bump(),
            }
        }
        self.out.append(&mut sub.out);
        Ok(())
    }

    fn read_heredocs(&mut self) -> R<()> {
        let docs = std::mem::take(&mut self.heredocs);
        for doc in docs {
            let mut body = String::new();
            loop {
                if self.peek().is_none() {
                    break;
                }
                let start = self.pos;
                while let Some(c) = self.next_char() {
                    if c == '\n' {
                        break;
                    }
                }
                let line = self.slice(start, self.pos);
                let line = line.trim_end_matches('\n').trim_end_matches('\r');
                let cmp = if doc.strip_tabs {
                    line.trim_start_matches('\t')
                } else {
                    line
                };
                if cmp == doc.delim {
                    break;
                }
                body.push_str(line);
                body.push('\n');
            }
            if doc.expand {
                self.scan_expansions(&body, Dialect::Sh, doc.depth, &doc.env)?;
            }
        }
        Ok(())
    }

    // ---- statements -------------------------------------------------------------------------------------------

    fn finish(&mut self, raw: Raw, sep: Sep, depth: u8, env: &mut Env) -> R<()> {
        if raw.funcdef {
            // `name()`: its body follows as segments of its own; this marks where the function came to exist. The
            // keywords before it open or close compound commands as they do before any command.
            for w in raw.words.iter().rev().skip(1).rev() {
                if SH_OPENERS.contains(&w.text.as_str()) {
                    self.compound += 1;
                } else if SH_CLOSERS.contains(&w.text.as_str()) {
                    self.compound = self.compound.saturating_sub(1);
                }
            }
            let mark = Seg {
                depth,
                sep,
                dialect: self.dialect,
                funcdef: true,
                scoped: self.compound > 0 || self.in_subshell,
                defs: raw.words.last().map(function_def).into_iter().collect(),
                ..Seg::default()
            };
            return self.emit(mark);
        }
        let mut words = raw.words;
        let mut prefix: Env = Vec::new();
        let mut call = raw.call;
        let mut net_member = self.dialect == Dialect::Pwsh && words.iter().any(|w| w.invokes);
        let (mut funcdef, mut detached) = (false, false);
        let mut defs: Vec<Def> = Vec::new();
        let mut loop_var: Option<String> = None;
        for (k, v, dynamic) in &raw.assigns {
            prefix.push((k.clone(), v.clone()));
            if words.is_empty() && !dynamic {
                self.vars.insert(k.clone(), v.clone());
            }
        }
        match self.dialect {
            Dialect::Sh => {
                while let Some(w0) = words.first().filter(|w| !w.quoted) {
                    let t = w0.text.as_str();
                    if SH_LEAD_KEYWORDS.contains(&t) {
                        if SH_OPENERS.contains(&t) {
                            self.compound += 1;
                        } else if SH_CLOSERS.contains(&t) {
                            self.compound = self.compound.saturating_sub(1);
                        }
                        words.remove(0);
                    } else if t == "function" {
                        // `function NAME [{] body...`: the body's first command may follow on this segment.
                        funcdef = true;
                        defs.extend(words.get(1).map(function_def));
                        words.drain(..words.len().min(2));
                    } else if t == "coproc" {
                        // `coproc [NAME] command`: the command runs in the background (a NAME only before a
                        // compound command).
                        detached = true;
                        words.remove(0);
                        if words
                            .get(1)
                            .is_some_and(|w| !w.quoted && SH_OPENERS.contains(&w.text.as_str()))
                        {
                            words.remove(0);
                        }
                    } else {
                        break;
                    }
                }
                if let Some(text) = segment_arith(&words) {
                    self.arith_mark(&text, true, depth);
                }
                if let Some(w0) = words.first()
                    && !w0.quoted
                {
                    if SH_STATEMENTS.contains(&w0.text.as_str()) {
                        if SH_OPENERS.contains(&w0.text.as_str()) {
                            self.compound += 1;
                        }
                        if matches!(w0.text.as_str(), "for" | "select")
                            && let Some(name) = words.get(1).filter(|w| !w.text.starts_with("(("))
                        {
                            loop_var = Some(name.text.clone());
                        }
                        words.clear();
                    } else if matches!(
                        w0.text.as_str(),
                        "export" | "declare" | "typeset" | "local" | "readonly"
                    ) {
                        for w in &words[1..] {
                            if let Some((k, v)) = split_assignment(&w.text) {
                                env.push((k.clone(), v.clone()));
                                prefix.push((k.clone(), v.clone()));
                                if !w.dynamic {
                                    self.vars.insert(k, v);
                                }
                            }
                        }
                    }
                }
                if words.is_empty() && raw.redirects.is_empty() {
                    env.extend(raw.assigns.iter().map(|(k, v, _)| (k.clone(), v.clone())));
                }
            }
            Dialect::Pwsh => {
                net_member |= member_assignment(&words);
                self.finish_pwsh(&mut words, &mut prefix, &mut call, env, &mut defs);
            }
            Dialect::Cmd => finish_cmd(&mut words, &mut prefix, env),
        }
        let mut full_env = env.clone();
        for p in &prefix {
            if !full_env.contains(p) {
                full_env.push(p.clone());
            }
        }
        let has_prefix = !prefix.is_empty();
        let scoped = self.dialect == Dialect::Sh && (self.compound > 0 || self.in_subshell);
        if funcdef {
            let mark = Seg {
                depth,
                dialect: self.dialect,
                funcdef: true,
                scoped,
                defs: std::mem::take(&mut defs),
                ..Seg::default()
            };
            self.emit(mark)?;
        }
        let seg = Seg {
            words,
            env: full_env,
            redirects: raw.redirects,
            depth,
            sep,
            dialect: self.dialect,
            net_member,
            detached,
            scoped,
            defs,
            loop_var,
            ..Seg::default()
        };
        if seg.words.is_empty()
            && !has_prefix
            && seg.redirects.is_empty()
            && !seg.net_member
            && seg.defs.is_empty()
            && seg.loop_var.is_none()
        {
            return Ok(());
        }
        self.emit(seg)
    }

    fn finish_pwsh(
        &mut self,
        words: &mut Vec<Word>,
        prefix: &mut Env,
        call: &mut bool,
        env: &mut Env,
        defs: &mut Vec<Def>,
    ) {
        if !*call && words.len() > 1 && words[0].text == "." && !words[0].quoted {
            words.remove(0);
            *call = true;
        }
        // Assignments: `$x = ...`, `$env:K = "V"`, `$env:K="V"`.
        if !*call
            && let Some(w0) = words.first()
            && w0.text.starts_with('$')
            && !w0.first_quoted
        {
            let (lhs, inline) = match w0.text.split_once('=') {
                Some((l, v)) if !l.is_empty() && !l.ends_with(['!', '<', '>']) => (l.to_string(), Some(v.to_string())),
                _ => (w0.text.clone(), None),
            };
            let op_follows = words.len() >= 2
                && !words[1].quoted
                && matches!(words[1].text.as_str(), "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "??=");
            if inline.is_some() || op_follows {
                let value = match &inline {
                    Some(v) => v.clone(),
                    None => words.get(2).map(|w| w.text.clone()).unwrap_or_default(),
                };
                // `$alias:x = 'cmd'`, `${function:x} = ...`: a name a later command runs (SEC.c2).
                let var = lhs
                    .trim_start_matches('$')
                    .trim_start_matches('{')
                    .trim_end_matches('}');
                for (drive, alias) in [("alias:", true), ("function:", false)] {
                    if let Some(name) = strip_prefix_ci(var, drive) {
                        let value = match &inline {
                            Some(v) => Some(Word::lit(v.clone())),
                            None => words.get(2).cloned(),
                        };
                        defs.push(Def {
                            alias,
                            name: Word::lit(name),
                            // A script block's body was read as commands of its own.
                            value: value.filter(|v| alias || !v.block),
                        });
                    }
                }
                // `$env:K`, `${env:K}`, and with a scope (`$global:env:K`, SEC.c2).
                let unscoped = ["global:", "script:", "local:", "private:"]
                    .iter()
                    .find_map(|s| strip_prefix_ci(var, s))
                    .unwrap_or(var);
                if let Some(name) = strip_prefix_ci(unscoped, "env:") {
                    env.push((name.to_string(), value.clone()));
                    prefix.push((name.to_string(), value.clone()));
                    self.vars.insert(format!("env:{}", name.to_lowercase()), value);
                }
                let rhs: Vec<Word> = if op_follows {
                    words.drain(2..).collect()
                } else {
                    Vec::new()
                };
                *words = rhs;
            }
        }
        if let Some(w0) = words.first() {
            let lower = w0.text.to_lowercase();
            // After a `|`, `foreach` is the `ForEach-Object` alias, not the loop keyword.
            let alias = self.after_pipe && lower == "foreach";
            if !w0.quoted && !alias && PWSH_KEYWORDS.contains(&lower.as_str()) {
                // `function NAME { body }`: the body is read as commands of its own; the name stays (SEC.c2).
                if matches!(lower.as_str(), "function" | "filter" | "workflow") {
                    defs.extend(words.get(1).filter(|w| !w.block).map(function_def));
                }
                words.clear();
                return;
            }
            let expression = w0.first_quoted
                || w0.text.starts_with('$')
                || w0.text.starts_with('@')
                || w0.text.starts_with('[')
                || (w0.dynamic && !w0.block)
                || ps_number(&w0.text)
                || (w0.text.starts_with('-') && w0.text.len() > 1);
            if w0.block || (!*call && expression) {
                if *call && w0.dynamic {
                    return;
                }
                words.clear();
                return;
            }
            // `Set-Item env:K V` and `New-Item -Path env:K -Value V`.
            if matches!(lower.as_str(), "set-item" | "si" | "new-item" | "ni") {
                let mut path = None;
                let mut value = None;
                let mut positional = Vec::new();
                let mut i = 1;
                while i < words.len() {
                    let t = words[i].text.to_lowercase();
                    if t.starts_with('-') && !words[i].quoted {
                        let name = t.trim_start_matches('-');
                        let next = words.get(i + 1).map(|w| w.text.clone());
                        if "path".starts_with(name) || "literalpath".starts_with(name) {
                            path = next;
                            i += 2;
                            continue;
                        }
                        if "value".starts_with(name) {
                            value = next;
                            i += 2;
                            continue;
                        }
                        i += 1;
                        continue;
                    }
                    positional.push(words[i].text.clone());
                    i += 1;
                }
                let path = path.or_else(|| positional.first().cloned());
                let value = value.or_else(|| positional.get(1).cloned()).unwrap_or_default();
                if let Some(p) = path
                    && p.len() > 4
                    && p[..4].eq_ignore_ascii_case("env:")
                {
                    let name = p[4..].to_string();
                    env.push((name.clone(), value.clone()));
                    prefix.push((name.clone(), value.clone()));
                    self.vars.insert(format!("env:{}", name.to_lowercase()), value);
                }
            }
        }
    }

    /// Unwraps wrappers and pushes the segment (or what it wraps).
    fn emit(&mut self, mut seg: Seg) -> R<()> {
        for _ in 0..16 {
            let w0 = seg.words.first().map(|w| w.text.clone());
            match self.unwrap(&mut seg)? {
                Step::Done => {
                    // `xargs` alone runs `echo`: the wrapper still runs, in front of a word it did not write.
                    if let Some(w) = w0
                        && seg.words.first().is_some_and(|f| f.text != w)
                    {
                        seg.wrappers.push(w);
                    }
                    break;
                }
                Step::Again => seg.wrappers.extend(w0),
                Step::Consumed => return Ok(()),
            }
        }
        if let Some(w0) = seg.words.first() {
            if (w0.dynamic && !w0.block) || sh_command_glob(&seg, w0) {
                seg.dynamic = true;
            }
            if seg.dialect == Dialect::Pwsh {
                let name = command_name(&w0.text);
                if matches!(name.as_str(), "iex" | "invoke-expression") || w0.text.contains("::") {
                    seg.dynamic = true;
                }
                pwsh_write_cmdlets(&mut seg);
            }
        }
        self.out.push(seg);
        Ok(())
    }

    fn unwrap(&mut self, seg: &mut Seg) -> R<Step> {
        let Some(w0) = seg.words.first() else {
            return Ok(Step::Done);
        };
        if w0.dynamic || sh_command_glob(seg, w0) {
            return Ok(Step::Done);
        }
        let name = command_name(&w0.text);
        let pwsh = seg.dialect == Dialect::Pwsh;
        match name.as_str() {
            "trap" if seg.dialect == Dialect::Sh => {
                // `trap [--] action signal...`: the action is a command string this shell runs later, as `eval`
                // would. `-` resets, `-l` and `-p` list, and a lone signal resets.
                let i = if seg.words.get(1).is_some_and(|w| w.text == "--") {
                    2
                } else {
                    1
                };
                match seg.words.get(i) {
                    Some(action) if seg.words.len() > i + 1 && !(action.text.starts_with('-') && !action.quoted) => {
                        if action.dynamic {
                            seg.dynamic = true;
                            return Ok(Step::Done);
                        }
                        let text = action.text.clone();
                        self.wrap_string(seg, &text, Dialect::Sh, self.vars.clone())
                    }
                    _ => Ok(Step::Done),
                }
            }
            "sh" | "bash" | "zsh" | "dash" | "ksh" | "ash" | "mksh" => self.unwrap_sh(seg),
            "pwsh" | "powershell" => self.unwrap_pwsh(seg),
            "cmd" => self.unwrap_cmd(seg),
            "eval" if !pwsh => {
                if seg.words.len() < 2 {
                    // `xargs eval`: the input is the code (SEC.d).
                    if seg.stdin_args {
                        seg.dynamic = true;
                        return Ok(Step::Done);
                    }
                    seg.words.clear();
                    return Ok(Step::Done);
                }
                let text = join(&seg.words[1..]);
                self.wrap_string(seg, &text, Dialect::Sh, self.vars.clone())
            }
            // A program in every shell (Git's `env.exe` from PowerShell or cmd too).
            "env" => Ok(unwrap_env(seg)),
            "command" | "builtin" if !pwsh => {
                let mut i = 1;
                while let Some(w) = seg.words.get(i) {
                    match w.text.as_str() {
                        "-p" => i += 1,
                        "-v" | "-V" => return Ok(Step::Done),
                        "--" => {
                            i += 1;
                            break;
                        }
                        _ => break,
                    }
                }
                Ok(strip(seg, i))
            }
            "exec" if !pwsh => {
                let mut i = 1;
                while let Some(w) = seg.words.get(i) {
                    match w.text.as_str() {
                        // `exec -c` runs the command with an empty environment (SEC.c2).
                        "-c" | "-cl" | "-lc" => {
                            seg.fresh.push(Fresh::Cleared("exec -c".into()));
                            i += 1;
                        }
                        "-l" => i += 1,
                        "-a" => i += 2,
                        "--" => {
                            i += 1;
                            break;
                        }
                        _ => break,
                    }
                }
                Ok(strip(seg, i))
            }
            "nohup" => {
                seg.detached = true;
                Ok(strip(seg, 1))
            }
            "setsid" if !pwsh => {
                let mut i = 1;
                let mut wait = false;
                while let Some(w) = seg.words.get(i) {
                    match w.text.as_str() {
                        "-w" | "--wait" => {
                            wait = true;
                            i += 1;
                        }
                        t if t.starts_with('-') => i += 1,
                        _ => break,
                    }
                }
                if !wait {
                    seg.detached = true;
                }
                Ok(strip(seg, i))
            }
            "time" if !pwsh => {
                let mut i = 1;
                while let Some(w) = seg.words.get(i) {
                    let t = w.text.clone();
                    match t.as_str() {
                        "-p" | "-a" | "-v" | "-q" | "--append" | "--verbose" | "--portability" | "--quiet" => i += 1,
                        "-f" | "--format" => i += 2,
                        "-o" | "--output" => {
                            if let Some(target) = seg.words.get(i + 1).cloned() {
                                seg.redirects.push(Redir {
                                    op: RedirOp::Write,
                                    stdout: false,
                                    target,
                                });
                            }
                            i += 2;
                        }
                        "--" => {
                            i += 1;
                            break;
                        }
                        _ if t.starts_with("--output=") => {
                            seg.redirects.push(Redir {
                                op: RedirOp::Write,
                                stdout: false,
                                target: Word::lit(&t["--output=".len()..]),
                            });
                            i += 1;
                        }
                        _ if t.starts_with("--format=") => i += 1,
                        _ => break,
                    }
                }
                Ok(strip(seg, i))
            }
            "nice" if !pwsh => {
                let mut i = 1;
                while let Some(w) = seg.words.get(i) {
                    let t = w.text.as_str();
                    if t == "-n" || t == "--adjustment" {
                        i += 2;
                    } else if t.starts_with("--adjustment=") || (t.starts_with('-') && t.len() > 1) {
                        i += 1;
                    } else {
                        break;
                    }
                }
                Ok(strip(seg, i))
            }
            "timeout" if !pwsh && seg.dialect == Dialect::Sh => {
                let mut i = 1;
                while let Some(w) = seg.words.get(i) {
                    let t = w.text.as_str();
                    match t {
                        "-s" | "-k" | "--signal" | "--kill-after" => i += 2,
                        "--" => {
                            i += 1;
                            break;
                        }
                        _ if t.starts_with('-') && t.len() > 1 => i += 1,
                        _ => break,
                    }
                }
                // The duration, then the command.
                Ok(strip(seg, i + 1))
            }
            "stdbuf" if !pwsh => {
                let mut i = 1;
                while let Some(w) = seg.words.get(i) {
                    let t = w.text.as_str();
                    match t {
                        "-i" | "-o" | "-e" => i += 2,
                        _ if t.starts_with('-') && t.len() > 1 => i += 1,
                        _ => break,
                    }
                }
                Ok(strip(seg, i))
            }
            "sudo" | "doas" => {
                // Both start the command in an environment they reset (`env_reset`; doas keeps a few variables).
                seg.fresh.push(Fresh::Cleared(name.clone()));
                let mut i = 1;
                while let Some(w) = seg.words.get(i) {
                    let t = w.text.as_str();
                    match t {
                        "-u" | "-g" | "-C" | "-D" | "-h" | "-p" | "-r" | "-t" | "-U" | "-T" => i += 2,
                        "--" => {
                            i += 1;
                            break;
                        }
                        _ if t.starts_with('-') && t.len() > 1 => i += 1,
                        _ => break,
                    }
                }
                Ok(strip(seg, i))
            }
            // A program in every shell (Git's `xargs.exe` from PowerShell too).
            "xargs" => {
                let mut i = 1;
                while let Some(w) = seg.words.get(i) {
                    let t = w.text.as_str();
                    match t {
                        "-a" | "-d" | "-E" | "-I" | "-L" | "-n" | "-P" | "-s" => i += 2,
                        "--" => {
                            i += 1;
                            break;
                        }
                        _ if t.starts_with('-') && t.len() > 1 => i += 1,
                        _ => break,
                    }
                }
                seg.stdin_args = true;
                if i >= seg.words.len() {
                    seg.words = vec![Word::lit("echo")];
                    return Ok(Step::Done);
                }
                Ok(strip(seg, i))
            }
            "find" if !pwsh => {
                self.find_exec(seg)?;
                Ok(Step::Done)
            }
            "npx" | "bunx" | "pnpx" => Ok(unwrap_package_runner(seg, 1)),
            "npm" | "pnpm" | "yarn" | "bun"
                if seg
                    .words
                    .get(1)
                    .is_some_and(|w| matches!(w.text.as_str(), "exec" | "dlx" | "x")) =>
            {
                Ok(unwrap_package_runner(seg, 2))
            }
            "cargo" if cargo_run_at(&seg.words).is_some() => Ok(unwrap_cargo_run(seg)),
            "start-process" | "saps" => Ok(start_process(seg)),
            "start" if pwsh => Ok(start_process(seg)),
            "start" => Ok(start_cmd(seg)),
            // `busybox APPLET args`: the applet runs as that command (SEC.c2).
            "busybox" => Ok(strip(seg, 1)),
            "wsl" => self.unwrap_wsl(seg),
            _ => Ok(Step::Done),
        }
    }

    /// `wsl [options] [--exec|-e] cmd args`, `wsl [options] -- cmd line`, `wsl [options] cmd line` (SEC.c2): the
    /// command runs in a Linux environment, which gets the Windows variables only through `WSLENV`, so without the
    /// agent's marker. `--exec` runs it as words; otherwise the rest is a command line for the default shell. A
    /// management option (`--list`, `--shutdown` ...) runs no command; `wsl` with no command is an interactive shell
    /// reading standard input.
    fn unwrap_wsl(&mut self, seg: &mut Seg) -> R<Step> {
        seg.fresh.push(Fresh::Cleared("wsl".into()));
        let mut i = 1;
        while let Some(w) = seg.words.get(i) {
            match w.text.as_str() {
                "-d" | "--distribution" | "-u" | "--user" | "--shell-type" | "--distribution-id" => i += 2,
                "--cd" => {
                    seg.chdir = seg.words.get(i + 1).cloned();
                    i += 2;
                }
                "--system" => i += 1,
                "-e" | "--exec" => {
                    if i + 1 >= seg.words.len() {
                        seg.dynamic = true;
                        return Ok(Step::Done);
                    }
                    seg.dialect = Dialect::Sh;
                    return Ok(strip(seg, i + 1));
                }
                t if t.starts_with('-') && t != "--" => return Ok(Step::Done),
                t => {
                    let from = if t == "--" { i + 1 } else { i };
                    let words = &seg.words[from.min(seg.words.len())..];
                    if words.is_empty() || words.iter().any(|w| w.dynamic) {
                        seg.dynamic = true;
                        return Ok(Step::Done);
                    }
                    let text = words
                        .iter()
                        .map(|w| crate::engine::quote_sh(&w.text))
                        .collect::<Vec<_>>()
                        .join(" ");
                    return self.wrap_string(seg, &text, Dialect::Sh, HashMap::new());
                }
            }
        }
        seg.dynamic = true;
        Ok(Step::Done)
    }

    /// Replaces `seg` with the commands of `text`, lexed one level deeper; the wrapper's redirections and
    /// separator go to the last of them.
    fn wrap_string(&mut self, seg: &mut Seg, text: &str, dialect: Dialect, vars: HashMap<String, String>) -> R<Step> {
        let depth = seg.depth + 1;
        if depth > MAX_DEPTH {
            return Err(self.err("the command nests deeper than 3 levels"));
        }
        let mut segs = lex_str(text, dialect, depth, seg.env.clone(), vars, self.nest + 1)
            .map_err(|e| LexError::new(self.offs[self.pos.min(self.chars.len())], e.message))?;
        let mut outer = seg.wrappers.clone();
        outer.extend(seg.words.first().map(|w| w.text.clone()));
        for s in &mut segs {
            s.detached |= seg.detached;
            s.stdin_args |= seg.stdin_args;
            if s.chdir.is_none() {
                s.chdir.clone_from(&seg.chdir);
            }
            s.wrappers.splice(0..0, outer.iter().cloned());
            s.fresh.splice(0..0, seg.fresh.iter().cloned());
        }
        match segs.iter_mut().rev().find(|s| s.depth == depth) {
            Some(last) => {
                last.redirects.append(&mut seg.redirects);
                // `sh -c 'job &'`: the job outlives the shell that started it.
                last.detached |= last.sep == Sep::Background;
                last.sep = seg.sep;
            }
            None => {
                if !seg.redirects.is_empty() {
                    segs.push(Seg {
                        env: seg.env.clone(),
                        redirects: std::mem::take(&mut seg.redirects),
                        depth,
                        sep: seg.sep,
                        dialect,
                        ..Seg::default()
                    });
                }
            }
        }
        self.out.extend(segs);
        Ok(Step::Consumed)
    }

    fn unwrap_sh(&mut self, seg: &mut Seg) -> R<Step> {
        let n = seg.words.len();
        let mut i = 1;
        let mut has_c = false;
        while i < n {
            let t = seg.words[i].text.clone();
            if t == "--" || t == "-" {
                i += 1;
                break;
            }
            if let Some(long) = t.strip_prefix("--") {
                // An interactive shell sources its rc file first: a file this check does not read (SEC.d).
                let rc = ["rcfile", "init-file"];
                if rc.iter().any(|r| long == *r || long.starts_with(&format!("{r}="))) {
                    seg.dynamic = true;
                    return Ok(Step::Done);
                }
                i += 1;
                continue;
            }
            if (t.starts_with('-') || t.starts_with('+')) && t.len() > 1 {
                let flags = &t[1..];
                if t.starts_with('-') && flags.contains('c') {
                    has_c = true;
                }
                i += if flags.ends_with(['o', 'O']) { 2 } else { 1 };
                continue;
            }
            break;
        }
        if !has_c {
            if i >= n {
                // The shell reads its commands from standard input.
                seg.dynamic = true;
            }
            return Ok(Step::Done);
        }
        let Some(cmd) = seg.words.get(i).cloned() else {
            // `xargs sh -c`: the script is the first word of the input (SEC.d).
            if seg.stdin_args {
                seg.dynamic = true;
                return Ok(Step::Done);
            }
            seg.words.clear();
            return Ok(Step::Done);
        };
        if cmd.dynamic {
            seg.dynamic = true;
            return Ok(Step::Done);
        }
        let mut vars: HashMap<String, String> = seg.env.iter().cloned().collect();
        let rest: Vec<&Word> = seg.words[i + 1..].iter().collect();
        for (k, w) in rest.iter().enumerate() {
            vars.insert(k.to_string(), w.text.clone());
        }
        let params: Vec<String> = rest.iter().skip(1).map(|w| w.text.clone()).collect();
        vars.insert("@".into(), params.join(" "));
        vars.insert("*".into(), params.join(" "));
        vars.insert("#".into(), params.len().to_string());
        self.wrap_string(seg, &cmd.text, Dialect::Sh, vars)
    }

    fn unwrap_pwsh(&mut self, seg: &mut Seg) -> R<Step> {
        let n = seg.words.len();
        let mut i = 1;
        while i < n {
            let w = &seg.words[i];
            let lower = w.text.to_lowercase();
            let Some(name) = lower.strip_prefix('-').or_else(|| lower.strip_prefix('/')) else {
                // PowerShell 5 reads a bare argument as the command.
                return self.pwsh_command_from(seg, i);
            };
            let name = name.split(':').next().unwrap_or(name);
            if name == "c" || (name.len() >= 3 && "command".starts_with(name)) {
                return self.pwsh_command_from(seg, i + 1);
            }
            if name == "e" || name == "ec" || (name.len() >= 2 && "encodedcommand".starts_with(name)) {
                let Some(arg) = seg.words.get(i + 1) else {
                    seg.dynamic = true;
                    return Ok(Step::Done);
                };
                return match decode_utf16_base64(&arg.text) {
                    Some(text) if !arg.dynamic => self.wrap_pwsh(seg, &text),
                    _ => {
                        seg.dynamic = true;
                        Ok(Step::Done)
                    }
                };
            }
            if name == "f" || (name.len() >= 2 && "file".starts_with(name)) {
                return Ok(Step::Done);
            }
            // `-WorkingDirectory`: the commands run there (SEC.d).
            if name.len() >= 2 && ("workingdirectory".starts_with(name) || name == "wd") {
                let w = &seg.words[i];
                match w.text.split_once(':') {
                    Some((_, v)) => {
                        seg.chdir = Some(Word {
                            text: v.to_string(),
                            ..w.clone()
                        });
                        i += 1;
                    }
                    None => {
                        seg.chdir = seg.words.get(i + 1).cloned();
                        i += 2;
                    }
                }
                continue;
            }
            let takes_value = [
                ("executionpolicy", 2),
                ("ep", 2),
                ("windowstyle", 1),
                ("inputformat", 3),
                ("if", 2),
                ("outputformat", 1),
                ("of", 2),
                ("workingdirectory", 2),
                ("wd", 2),
                ("configurationname", 3),
                ("custompipename", 3),
                ("settingsfile", 2),
                ("version", 1),
                ("psconsolefile", 3),
            ]
            .iter()
            .any(|(full, min)| name.len() >= *min && full.starts_with(name));
            i += if takes_value { 2 } else { 1 };
        }
        // No command: an interactive shell or commands from standard input.
        seg.dynamic = true;
        Ok(Step::Done)
    }

    fn pwsh_command_from(&mut self, seg: &mut Seg, from: usize) -> R<Step> {
        let words = &seg.words[from.min(seg.words.len())..];
        if words.is_empty() || words.iter().any(|w| w.dynamic) || (words.len() == 1 && words[0].text == "-") {
            seg.dynamic = true;
            return Ok(Step::Done);
        }
        let text = join(words);
        self.wrap_pwsh(seg, &text)
    }

    /// `wrap_string` for a PowerShell wrapper's code: each segment it yields keeps the code it came from
    /// (the innermost wrapper's, when wrappers nest).
    fn wrap_pwsh(&mut self, seg: &mut Seg, text: &str) -> R<Step> {
        let start = self.out.len();
        let step = self.wrap_string(seg, text, Dialect::Pwsh, HashMap::new())?;
        for s in self.out.iter_mut().skip(start) {
            if s.pwsh_text.is_none() {
                s.pwsh_text = Some(text.to_string());
            }
        }
        Ok(step)
    }

    fn unwrap_cmd(&mut self, seg: &mut Seg) -> R<Step> {
        let n = seg.words.len();
        let mut i = 1;
        while i < n {
            let lower = seg.words[i].text.to_lowercase();
            let flag = lower.trim_start_matches('/');
            if lower.starts_with('/') && matches!(flag, "c" | "k" | "r") {
                return self.cmd_command_from(seg, i + 1, None);
            }
            if lower.starts_with('/') && !lower.starts_with("//") && flag.len() > 1 && flag.starts_with(['c', 'k']) {
                // `cmd /cdir`: the command follows the switch directly.
                let first = seg.words[i].text[2..].to_string();
                return self.cmd_command_from(seg, i + 1, Some(first));
            }
            if lower.starts_with('/') {
                i += 1;
                continue;
            }
            break;
        }
        seg.dynamic = i >= n;
        Ok(Step::Done)
    }

    fn cmd_command_from(&mut self, seg: &mut Seg, from: usize, first: Option<String>) -> R<Step> {
        let words = &seg.words[from.min(seg.words.len())..];
        if words.iter().any(|w| w.dynamic) {
            seg.dynamic = true;
            return Ok(Step::Done);
        }
        // cmd strips the outer quotes of what follows `/c`, `/k` or `/r` (`cmd /c "git push origin"`), so a first
        // word that came quoted starts the command line itself; it is not one program name with spaces.
        let verbatim_first = first.is_none();
        let mut text = first.unwrap_or_default();
        for (k, w) in words.iter().enumerate() {
            if !text.is_empty() {
                text.push(' ');
            }
            if k == 0 && verbatim_first {
                text.push_str(&w.text);
            } else if w.text.contains([' ', '\t', '&', '|', '<', '>']) {
                text.push('"');
                text.push_str(&w.text);
                text.push('"');
            } else {
                text.push_str(&w.text);
            }
        }
        if text.trim().is_empty() {
            // `xargs cmd /c`: the input is the command line (SEC.d).
            if seg.stdin_args {
                seg.dynamic = true;
                return Ok(Step::Done);
            }
            seg.words.clear();
            return Ok(Step::Done);
        }
        self.wrap_string(seg, &text, Dialect::Cmd, HashMap::new())
    }

    fn find_exec(&mut self, seg: &mut Seg) -> R<()> {
        let mut i = 1;
        let mut nested = Vec::new();
        while i < seg.words.len() {
            if matches!(seg.words[i].text.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir") {
                let mut j = i + 1;
                let mut words = Vec::new();
                while j < seg.words.len() && !matches!(seg.words[j].text.as_str(), ";" | "+") {
                    words.push(seg.words[j].clone());
                    j += 1;
                }
                if !words.is_empty() {
                    nested.push(words);
                }
                i = j + 1;
                continue;
            }
            i += 1;
        }
        if nested.is_empty() {
            return Ok(());
        }
        let depth = seg.depth + 1;
        if depth > MAX_DEPTH {
            return Err(self.err("the command nests deeper than 3 levels"));
        }
        let mut outer = seg.wrappers.clone();
        outer.extend(seg.words.first().map(|w| w.text.clone()));
        for words in nested {
            let inner = Seg {
                words,
                env: seg.env.clone(),
                depth,
                dialect: Dialect::Sh,
                sep: Sep::Seq,
                wrappers: outer.clone(),
                fresh: seg.fresh.clone(),
                ..Seg::default()
            };
            self.emit(inner)?;
        }
        Ok(())
    }
}

/// `t` without `prefix`, compared ignoring ASCII case, or `None` (never splits a character).
pub(crate) fn strip_prefix_ci<'t>(t: &'t str, prefix: &str) -> Option<&'t str> {
    t.get(..prefix.len())
        .filter(|p| p.eq_ignore_ascii_case(prefix))
        .map(|_| &t[prefix.len()..])
}

/// A function defined under `name`, whose body the lexer reads as commands of their own.
fn function_def(name: &Word) -> Def {
    Def {
        alias: false,
        name: name.clone(),
        value: None,
    }
}

fn join(words: &[Word]) -> String {
    words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ")
}

/// `npx [opts] <package>[@version] args`, `pnpm dlx ...`, `npm exec -- ...`: the package runs as the command, under
/// the package's own name (`@scope/tool@1` runs as `@scope/tool`, whose command name is `tool`). `skip` is the
/// number of words before the options.
fn unwrap_package_runner(seg: &mut Seg, skip: usize) -> Step {
    let mut i = skip;
    let mut package: Option<String> = None;
    while let Some(w) = seg.words.get(i) {
        let t = w.text.as_str();
        match t {
            "--" => {
                i += 1;
                break;
            }
            "-p" | "--package" => {
                package = seg.words.get(i + 1).map(|w| w.text.clone());
                i += 2;
            }
            _ if t.starts_with("--package=") => {
                package = Some(t["--package=".len()..].to_string());
                i += 1;
            }
            _ if t.starts_with('-') && t.len() > 1 => i += 1,
            _ => break,
        }
    }
    if i >= seg.words.len() {
        return Step::Done;
    }
    seg.words.drain(..i);
    // With `-p <package>`, the first word is the package's binary; without it, the word is the package.
    if package.is_none() {
        let t = seg.words[0].text.clone();
        let cut = if let Some(rest) = t.strip_prefix('@') {
            rest.find('@').map(|k| k + 1)
        } else {
            t.find('@')
        };
        if let Some(k) = cut.filter(|k| *k > 0) {
            seg.words[0].text = t[..k].to_string();
        }
    }
    Step::Again
}

/// Where `run` (or its alias `r`) stands in a `cargo` command line, after an optional `+toolchain` and cargo's
/// global options (`cargo +nightly -q --color never run`); `None` when the subcommand is another one.
pub(crate) fn cargo_run_at<W: AsRef<str>>(words: &[W]) -> Option<usize> {
    // Global options that take a value as the next word.
    const VALUED: &[&str] = &["--color", "--config", "-Z", "-C"];
    let mut i = 1;
    if words.get(i).is_some_and(|w| w.as_ref().starts_with('+')) {
        i += 1;
    }
    while let Some(w) = words.get(i) {
        let t = w.as_ref();
        if matches!(t, "run" | "r") {
            return Some(i);
        }
        if !t.starts_with('-') || t == "--" {
            return None;
        }
        i += if VALUED.contains(&t) { 2 } else { 1 };
    }
    None
}

/// `cargo [+toolchain] [global options] run|r [--bin B | -p P] [opts] [-- args]`: the built binary runs as `B`
/// (or `P`) with `args`. Without a binary or package name the program is not known here, and the segment stays
/// `cargo run`.
fn unwrap_cargo_run(seg: &mut Seg) -> Step {
    let mut bin: Option<String> = None;
    let mut package: Option<String> = None;
    let mut dashdash = None;
    let Some(at) = cargo_run_at(&seg.words) else {
        return Step::Done;
    };
    let mut i = at + 1;
    while let Some(w) = seg.words.get(i) {
        let t = w.text.as_str();
        match t {
            "--" => {
                dashdash = Some(i);
                break;
            }
            "--bin" => {
                bin = seg.words.get(i + 1).map(|w| w.text.clone());
                i += 2;
            }
            "-p" | "--package" => {
                package = seg.words.get(i + 1).map(|w| w.text.clone());
                i += 2;
            }
            _ if t.starts_with("--bin=") => {
                bin = Some(t["--bin=".len()..].to_string());
                i += 1;
            }
            _ if t.starts_with("--package=") => {
                package = Some(t["--package=".len()..].to_string());
                i += 1;
            }
            _ => i += 1,
        }
    }
    let Some(name) = bin.or(package) else {
        return Step::Done;
    };
    let rest: Vec<Word> = match dashdash {
        Some(d) => seg.words[d + 1..].to_vec(),
        None => Vec::new(),
    };
    seg.words = std::iter::once(Word::lit(name)).chain(rest).collect();
    Step::Again
}

fn strip(seg: &mut Seg, n: usize) -> Step {
    if n == 0 || n >= seg.words.len() {
        return Step::Done;
    }
    seg.words.drain(..n);
    Step::Again
}

fn pwsh_escape(c: char) -> char {
    match c {
        'n' => '\n',
        't' => '\t',
        'r' => '\r',
        '0' => '\0',
        'a' => '\u{7}',
        'b' => '\u{8}',
        'e' => '\u{1b}',
        'f' => '\u{c}',
        'v' => '\u{b}',
        other => other,
    }
}

fn unwrap_env(seg: &mut Seg) -> Step {
    let mut i = 1;
    while i < seg.words.len() {
        let t = seg.words[i].text.clone();
        // GNU env reads a unique prefix of a long option (`--ignore-e`, `--uns`) and bundled short ones (`-iu X`).
        let long = t.strip_prefix("--").map(|l| l.split_once('=').map_or(l, |(n, _)| n));
        let long_is = |full: &str, min: usize| long.is_some_and(|l| l.len() >= min && full.starts_with(l));
        if t == "-" || long_is("ignore-environment", 8) {
            seg.fresh.push(Fresh::Cleared("env -i".into()));
            i += 1;
            continue;
        }
        if long_is("unset", 1) {
            let name = match t.split_once('=') {
                Some((_, v)) => {
                    i += 1;
                    v.to_string()
                }
                None => {
                    i += 2;
                    seg.words.get(i - 1).map(|w| w.text.clone()).unwrap_or_default()
                }
            };
            seg.fresh.push(Fresh::Unset(name));
            continue;
        }
        // `-a NAME`, `--argv0 NAME` and BSD's `-P PATH` take a value.
        if matches!(t.as_str(), "-a" | "-P") || (long_is("argv0", 1) && !t.contains('=')) {
            i += 2;
            continue;
        }
        // A bundle of short options: `-i` clears, `-u NAME` (or `-uNAME`) removes; `-C`, `-S` and the rest are below.
        if t.len() > 2 && t.starts_with('-') && !t.starts_with("--") && !t.starts_with("-S") && !t.starts_with("-C") {
            let letters: Vec<char> = t[1..].chars().collect();
            let mut k = 0;
            let mut took_next = false;
            while k < letters.len() {
                match letters[k] {
                    'i' => seg.fresh.push(Fresh::Cleared("env -i".into())),
                    'u' => {
                        let rest: String = letters[k + 1..].iter().collect();
                        let name = if rest.is_empty() {
                            took_next = true;
                            seg.words.get(i + 1).map(|w| w.text.clone()).unwrap_or_default()
                        } else {
                            rest
                        };
                        seg.fresh.push(Fresh::Unset(name));
                        break;
                    }
                    _ => {}
                }
                k += 1;
            }
            i += if took_next { 2 } else { 1 };
            continue;
        }
        match t.as_str() {
            "-i" => {
                seg.fresh.push(Fresh::Cleared("env -i".into()));
                i += 1;
            }
            "-0" | "--null" | "-v" | "--debug" => i += 1,
            "-u" => {
                seg.fresh.push(Fresh::Unset(
                    seg.words.get(i + 1).map(|w| w.text.clone()).unwrap_or_default(),
                ));
                i += 2;
            }
            "-C" | "--chdir" => {
                seg.chdir = seg.words.get(i + 1).cloned();
                i += 2;
            }
            "-S" | "--split-string" => {
                let Some(arg) = seg.words.get(i + 1).cloned() else {
                    return Step::Done;
                };
                // The string's words are env's own (`-S '-i x'` clears the environment, SEC.c2): they take the
                // option's place and are read again.
                seg.words.splice(i..i + 2, split_string(&arg.text, arg.dynamic));
            }
            "--" => {
                i += 1;
                break;
            }
            _ if t.starts_with("--unset=") => i += 1,
            _ if t.starts_with("--chdir=") => {
                seg.chdir = Some(Word::lit(&t["--chdir=".len()..]));
                i += 1;
            }
            _ if t.starts_with("--split-string=") || (t.starts_with("-S") && t.len() > 2) => {
                let arg = if let Some(a) = t.strip_prefix("--split-string=") {
                    a
                } else {
                    &t[2..]
                };
                let words = split_string(arg, false);
                seg.words.splice(i..i + 1, words);
            }
            _ if t.starts_with('-') && t.len() > 1 => i += 1,
            _ => {
                if let Some((k, v)) = split_assignment(&t) {
                    seg.env.push((k, v));
                    i += 1;
                    continue;
                }
                break;
            }
        }
    }
    strip(seg, i)
}

/// The words of `env -S STRING`, split at blanks; GNU `env -S` expands `${VAR}` in the string itself (SEC.d).
fn split_string(text: &str, dynamic: bool) -> Vec<Word> {
    text.split_whitespace()
        .map(|t| Word {
            dynamic: dynamic || t.contains('$'),
            ..Word::lit(t)
        })
        .collect()
}

/// The value of a PowerShell parameter (prefix-matched, case-insensitive), or the positional at `pos`.
pub(crate) fn ps_param(words: &[Word], names: &[&str], pos: Option<usize>, switches: &[&str]) -> Option<Word> {
    let mut positional = Vec::new();
    let mut i = 1;
    while i < words.len() {
        let w = &words[i];
        let lower = w.text.to_lowercase();
        if let Some(name) = lower.strip_prefix('-')
            && !w.quoted
            && !name.is_empty()
        {
            let (name, attached) = match name.split_once(':') {
                Some((n, v)) => (n.to_string(), Some(v.to_string())),
                None => (name.to_string(), None),
            };
            let exact = names.iter().any(|n| *n == name);
            if !exact && switches.iter().any(|s| s.starts_with(name.as_str())) {
                i += 1;
                continue;
            }
            let hit = exact || names.iter().any(|n| n.starts_with(name.as_str()));
            let value = match &attached {
                Some(v) => Some(Word::lit(v.clone())),
                None => words.get(i + 1).cloned(),
            };
            if hit {
                return value;
            }
            i += if attached.is_some() { 1 } else { 2 };
            continue;
        }
        positional.push(w.clone());
        i += 1;
    }
    pos.and_then(|p| positional.get(p).cloned())
}

pub(crate) fn has_switch(words: &[Word], full: &str, min: usize) -> bool {
    words.iter().skip(1).any(|w| {
        let lower = w.text.to_lowercase();
        let name = lower.trim_start_matches(['-', '/']);
        let name = name.split(':').next().unwrap_or(name);
        (lower.starts_with('-') || lower.starts_with('/')) && name.len() >= min && full.starts_with(name)
    })
}

/// `Start-Process git -ArgumentList 'push','origin'`: the started command, detached unless `-Wait`.
fn start_process(seg: &mut Seg) -> Step {
    const SWITCHES: &[&str] = &[
        "wait",
        "nonewwindow",
        "passthru",
        "loaduserprofile",
        "usenewenvironment",
    ];
    let file = ps_param(&seg.words, &["filepath", "path", "pspath", "lp"], Some(0), SWITCHES);
    let args = ps_param(&seg.words, &["argumentlist", "args"], Some(1), SWITCHES);
    let wait = has_switch(&seg.words, "wait", 1);
    for (names, op) in [
        (&["redirectstandardoutput"][..], RedirOp::Write),
        (&["redirectstandarderror"][..], RedirOp::Write),
        (&["redirectstandardinput"][..], RedirOp::Read),
    ] {
        if let Some(target) = ps_param(&seg.words, names, None, SWITCHES) {
            seg.redirects.push(Redir {
                op,
                stdout: false,
                target,
            });
        }
    }
    if let Some(dir) = ps_param(&seg.words, &["workingdirectory"], None, SWITCHES) {
        seg.chdir = Some(dir);
    }
    // SEC.c2: a new environment (the user's own, from the registry), one given whole, another user's, or an elevated
    // one (UAC builds it afresh) has no agent marker; without `-NoNewWindow` the command gets a console of its own.
    let verb = ps_param(&seg.words, &["verb"], None, SWITCHES);
    let elevated = verb.is_some_and(|v| v.dynamic || v.text.to_lowercase().starts_with("runas"));
    if has_switch(&seg.words, "usenewenvironment", 1)
        || has_switch(&seg.words, "environment", 2)
        || has_switch(&seg.words, "credential", 2)
        || elevated
    {
        seg.fresh
            .push(Fresh::Cleared("Start-Process -UseNewEnvironment".into()));
    }
    if !has_switch(&seg.words, "nonewwindow", 1) {
        seg.fresh.push(Fresh::Console("Start-Process".into()));
    }
    let Some(file) = file else {
        return Step::Done;
    };
    let mut words = vec![file];
    if let Some(args) = args {
        let dynamic = args.dynamic;
        words.extend(
            args.text
                .split([',', ' ', '\t'])
                .filter(|s| !s.is_empty())
                .map(|s| Word {
                    dynamic,
                    ..Word::lit(s)
                }),
        );
    }
    seg.words = words;
    seg.detached |= !wait;
    seg.dialect = Dialect::Sh;
    Step::Again
}

/// The Windows `start` command (also Git Bash's `start` script): `start ["title"] [/opts] cmd args`.
fn start_cmd(seg: &mut Seg) -> Step {
    let mut i = 1;
    let mut wait = false;
    let mut console = true;
    if seg.words.get(1).is_some_and(|w| w.first_quoted) {
        i = 2;
    }
    while let Some(w) = seg.words.get(i) {
        let lower = w.text.to_lowercase();
        let flag = lower.trim_start_matches('/');
        if lower.starts_with('/') {
            if flag == "wait" {
                wait = true;
            }
            if flag == "b" {
                console = false;
            }
            i += if matches!(flag, "d" | "node" | "affinity" | "machine") {
                2
            } else {
                1
            };
            continue;
        }
        break;
    }
    if i >= seg.words.len() {
        return Step::Done;
    }
    seg.detached |= !wait;
    if console {
        seg.fresh.push(Fresh::Console("start".into()));
    }
    strip(seg, i)
}

fn finish_cmd(words: &mut Vec<Word>, prefix: &mut Env, env: &mut Env) {
    if let Some(w0) = words.first_mut()
        && let Some(rest) = w0.text.strip_prefix('@')
    {
        w0.text = rest.to_string();
        if w0.text.is_empty() {
            words.remove(0);
        }
    }
    loop {
        let Some(w0) = words.first() else { return };
        match w0.text.to_lowercase().as_str() {
            "rem" | "::" => {
                words.clear();
                return;
            }
            // `call` runs the command that follows it (SEC.d).
            "else" | "call" => {
                words.remove(0);
            }
            "if" => {
                let mut i = 1;
                while words
                    .get(i)
                    .is_some_and(|w| matches!(w.text.to_lowercase().as_str(), "/i" | "not"))
                {
                    i += 1;
                }
                let cond = words.get(i).map(|w| w.text.to_lowercase()).unwrap_or_default();
                if matches!(cond.as_str(), "exist" | "defined" | "errorlevel" | "cmdextversion") {
                    i += 2;
                } else if words.get(i + 1).is_some_and(|w| {
                    w.text == "=="
                        || matches!(
                            w.text.to_uppercase().as_str(),
                            "EQU" | "NEQ" | "LSS" | "LEQ" | "GTR" | "GEQ"
                        )
                }) {
                    i += 3;
                } else {
                    i += 1;
                }
                words.drain(..i.min(words.len()));
            }
            "for" => match words.iter().position(|w| w.text.eq_ignore_ascii_case("do")) {
                Some(p) => {
                    words.drain(..=p);
                }
                None => {
                    words.clear();
                    return;
                }
            },
            "set" => {
                // `set /p X=` reads a value and `set /a X=1,Y+=2` computes one (SEC.c2): the names go into the
                // assignments with an empty value, not into the prefix, so no later `%X%` reads as known.
                let assigned = |t: &str| {
                    t.split_once('=')
                        .map(|(k, _)| k.trim_matches(|c: char| !(c.is_alphanumeric() || c == '_')).to_string())
                        .filter(|k| !k.is_empty())
                };
                match words.get(1).map(|w| w.text.to_ascii_lowercase()) {
                    Some(o) if o == "/p" => {
                        env.extend(words.get(2).and_then(|w| assigned(&w.text)).map(|k| (k, String::new())))
                    }
                    Some(o) if o == "/a" => {
                        let expr: Vec<&str> = words[2..].iter().map(|w| w.text.as_str()).collect();
                        let expr = expr.join(" ");
                        env.extend(expr.split(',').filter_map(assigned).map(|k| (k, String::new())));
                    }
                    _ => {
                        if let Some(w1) = words.get(1)
                            && !w1.text.starts_with('/')
                            && let Some((k, v)) = w1.text.split_once('=')
                        {
                            env.push((k.to_string(), v.to_string()));
                            prefix.push((k.to_string(), v.to_string()));
                        }
                    }
                }
                return;
            }
            _ => return,
        }
    }
}

/// PowerShell cmdlets that write a file: their path goes into the redirections.
fn pwsh_write_cmdlets(seg: &mut Seg) {
    let Some(w0) = seg.words.first() else { return };
    let name = command_name(&w0.text);
    let (names, pos): (&[&str], usize) = match name.as_str() {
        "out-file" => (&["filepath", "literalpath", "path"], 0),
        "set-content" | "sc" | "add-content" | "ac" => (&["path", "literalpath", "pspath", "lp"], 0),
        "tee-object" => (&["filepath", "literalpath", "path"], 0),
        _ => return,
    };
    let switches: &[&str] = &[
        "append",
        "force",
        "noclobber",
        "nonewline",
        "passthru",
        "whatif",
        "confirm",
        "asbytestream",
    ];
    let mut words = seg.words.clone();
    // `-Value` and `-Encoding` take values that are not paths.
    let mut i = 1;
    while i < words.len() {
        let lower = words[i].text.to_lowercase();
        if let Some(n) = lower.strip_prefix('-')
            && !words[i].quoted
            && [
                "value",
                "encoding",
                "inputobject",
                "width",
                "variable",
                "stream",
                "filter",
                "include",
                "exclude",
            ]
            .iter()
            .any(|v| n.len() >= 2 && v.starts_with(n))
        {
            words.drain(i..(i + 2).min(words.len()));
            continue;
        }
        i += 1;
    }
    if let Some(target) = ps_param(&words, names, Some(pos), switches) {
        let append = matches!(name.as_str(), "add-content" | "ac") || has_switch(&seg.words, "append", 2);
        seg.redirects.push(Redir {
            op: if append { RedirOp::Append } else { RedirOp::Write },
            stdout: false,
            target,
        });
    }
}

/// `-EncodedCommand`: base64 of UTF-16LE text.
fn decode_utf16_base64(s: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(s.len() * 3 / 4);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for c in s.chars() {
        let v = match c {
            'A'..='Z' => c as u32 - 'A' as u32,
            'a'..='z' => c as u32 - 'a' as u32 + 26,
            '0'..='9' => c as u32 - '0' as u32 + 52,
            '+' | '-' => 62,
            '/' | '_' => 63,
            '=' => break,
            c if c.is_whitespace() => continue,
            _ => return None,
        };
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push(((acc >> bits) & 0xff) as u8);
        }
    }
    if bytes.len() % 2 != 0 {
        return None;
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| u16::from_le_bytes(*b))
        .collect();
    String::from_utf16(&units).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argvs(cmd: &str, shell: Shell) -> Vec<Vec<String>> {
        split(cmd, shell).unwrap().into_iter().map(|s| s.argv).collect()
    }

    fn sh(cmd: &str) -> Vec<Vec<String>> {
        argvs(cmd, Shell::Sh)
    }

    fn ps(cmd: &str) -> Vec<Vec<String>> {
        argvs(cmd, Shell::PowerShell)
    }

    fn v(words: &[&str]) -> Vec<String> {
        words.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn lexer_splits_on_operators() {
        assert_eq!(
            sh("a 1; b 2 && c || d | e & f\ng"),
            vec![
                v(&["a", "1"]),
                v(&["b", "2"]),
                v(&["c"]),
                v(&["d"]),
                v(&["e"]),
                v(&["f"]),
                v(&["g"])
            ]
        );
    }

    /// SEC.c2: the wrappers that start a command elsewhere than in the agent's environment are recorded on what they
    /// run, through nested shells too, and `busybox` and `wsl` are unwrapped; function and PowerShell alias or
    /// function variable definitions keep their names.
    #[test]
    fn lexer_records_fresh_environments_and_definitions() {
        let fresh = |cmd: &str, shell: Shell| -> Vec<(Vec<String>, Vec<Fresh>)> {
            lex(cmd, shell)
                .unwrap()
                .into_iter()
                .filter(|s| !s.words.is_empty())
                .map(|s| (s.argv(), s.fresh))
                .collect()
        };
        let cleared = |f: &str| Fresh::Cleared(f.to_string());
        assert_eq!(
            fresh("env -iu CASTER_ROLE git status", Shell::Sh),
            vec![(
                v(&["git", "status"]),
                vec![cleared("env -i"), Fresh::Unset("CASTER_ROLE".into())]
            )]
        );
        assert_eq!(
            fresh("env --unset=X -a name --uns Y caster", Shell::Sh),
            vec![(v(&["caster"]), vec![Fresh::Unset("X".into()), Fresh::Unset("Y".into())])]
        );
        assert_eq!(
            fresh("sh -c 'exec -c caster status'", Shell::Sh),
            vec![(v(&["caster", "status"]), vec![cleared("exec -c")])]
        );
        assert_eq!(
            fresh("wsl -d Ubuntu -- sh -c 'caster go'", Shell::Sh),
            vec![(v(&["caster", "go"]), vec![cleared("wsl")])]
        );
        assert_eq!(
            fresh("wsl --list", Shell::Sh),
            vec![(v(&["wsl", "--list"]), vec![cleared("wsl")])]
        );
        assert_eq!(
            fresh("busybox env -i caster", Shell::Sh),
            vec![(v(&["caster"]), vec![cleared("env -i")])]
        );
        assert_eq!(
            fresh(
                "Start-Process caster -ArgumentList go -UseNewEnvironment",
                Shell::PowerShell
            ),
            vec![(
                v(&["caster", "go"]),
                vec![
                    cleared("Start-Process -UseNewEnvironment"),
                    Fresh::Console("Start-Process".into())
                ]
            )]
        );
        assert_eq!(
            fresh("cmd /c start /wait caster go", Shell::PowerShell),
            vec![(v(&["caster", "go"]), vec![Fresh::Console("start".into())])]
        );
        assert_eq!(fresh("cmd /c start /b caster go", Shell::PowerShell)[0].1, vec![]);
        let defs = |cmd: &str, shell: Shell| -> Vec<(bool, String, Option<String>)> {
            lex(cmd, shell)
                .unwrap()
                .into_iter()
                .flat_map(|s| s.defs)
                .map(|d| (d.alias, d.name.text, d.value.map(|w| w.text)))
                .collect()
        };
        assert_eq!(
            defs("caster() { git status; }", Shell::Sh),
            vec![(false, "caster".into(), None)]
        );
        assert_eq!(defs("function f { true; }", Shell::Sh), vec![(false, "f".into(), None)]);
        assert_eq!(
            defs("function f { git status }", Shell::PowerShell),
            vec![(false, "f".into(), None)]
        );
        assert_eq!(
            defs("$alias:c = 'caster'; ${function:g} = 'git status'", Shell::PowerShell),
            vec![
                (true, "c".into(), Some("caster".into())),
                (false, "g".into(), Some("git status".into()))
            ]
        );
        assert_eq!(
            defs("$function:g = { git status }", Shell::PowerShell),
            vec![(false, "g".into(), None)]
        );
    }

    #[test]
    fn lexer_resolves_quotes_and_escapes() {
        assert_eq!(
            sh(r#"git commit -m "a --no-verify; b" -m 'x && y' c\ d"#),
            vec![v(&["git", "commit", "-m", "a --no-verify; b", "-m", "x && y", "c d"])]
        );
        assert_eq!(sh(r#"g''it pu\sh"#), vec![v(&["git", "push"])]);
        assert_eq!(sh("echo $'a\\tb'"), vec![v(&["echo", "a\tb"])]);
    }

    #[test]
    fn lexer_nests_substitutions_first() {
        let segs = split("echo $(git rev-parse HEAD) `git status`", Shell::Sh).unwrap();
        let got: Vec<(Vec<String>, u8)> = segs.into_iter().map(|s| (s.argv, s.depth)).collect();
        assert_eq!(got[0], (v(&["git", "rev-parse", "HEAD"]), 1));
        assert_eq!(got[1], (v(&["git", "status"]), 1));
        assert_eq!(got[2].1, 0);
        assert_eq!(got[2].0[0], "echo");
    }

    #[test]
    fn lexer_unwraps_wrappers() {
        assert_eq!(sh("bash -lc 'git push origin'"), vec![v(&["git", "push", "origin"])]);
        assert_eq!(
            sh("env -i GIT_DIR=x nohup time git status"),
            vec![v(&["git", "status"])]
        );
        let segs = split("env GIT_DIR=x git status", Shell::Sh).unwrap();
        assert_eq!(segs[0].env, vec![("GIT_DIR".to_string(), "x".to_string())]);
        assert_eq!(sh("eval 'git  push'"), vec![v(&["git", "push"])]);
        assert_eq!(sh("cmd /c git push"), vec![v(&["git", "push"])]);
        assert_eq!(
            sh("npx -y @scope/tool@1.2 -p hi"),
            vec![v(&["@scope/tool", "-p", "hi"])]
        );
        assert_eq!(sh("pnpm dlx tool@latest go"), vec![v(&["tool", "go"])]);
        assert_eq!(sh("cargo run -q -p app -- go now"), vec![v(&["app", "go", "now"])]);
        assert_eq!(sh("cargo run --bin=app"), vec![v(&["app"])]);
        assert_eq!(sh("cargo run -- go"), vec![v(&["cargo", "run", "--", "go"])]);
        assert_eq!(sh("cargo +nightly run -p app -- go"), vec![v(&["app", "go"])]);
        assert_eq!(sh("cargo r --bin=app"), vec![v(&["app"])]);
        assert_eq!(sh("cargo -q --color never run -p app"), vec![v(&["app"])]);
        assert_eq!(sh("cargo build -p app"), vec![v(&["cargo", "build", "-p", "app"])]);
        assert_eq!(
            sh("cargo +nightly test -p app"),
            vec![v(&["cargo", "+nightly", "test", "-p", "app"])]
        );
        assert_eq!(
            sh("cmd /c \"git push origin main\""),
            vec![v(&["git", "push", "origin", "main"])]
        );
        assert_eq!(
            sh("cmd.exe /s /c \"git push\" origin"),
            vec![v(&["git", "push", "origin"])]
        );
        assert_eq!(sh("pwsh -NoProfile -Command \"git push\""), vec![v(&["git", "push"])]);
        assert_eq!(
            sh("echo x | xargs git push"),
            vec![v(&["echo", "x"]), v(&["git", "push"])]
        );
        assert_eq!(sh("sh -c 'git $1' _ push"), vec![v(&["git", "push"])]);
        assert_eq!(sh("find . -name x -exec git push \\;")[0], v(&["git", "push"]));
    }

    #[test]
    fn lexer_marks_dynamic_command_names() {
        let segs = split("$CMD push; X=git; $X status", Shell::Sh).unwrap();
        assert!(segs[0].dynamic);
        // A known assignment is substituted.
        assert_eq!(segs.last().unwrap().argv, v(&["git", "status"]));
        assert!(!segs.last().unwrap().dynamic);
        let segs = split("iex 'git push'", Shell::PowerShell).unwrap();
        assert!(segs[0].dynamic);
        let segs = split("& $tool push", Shell::PowerShell).unwrap();
        assert!(segs[0].dynamic);
    }

    #[test]
    fn lexer_keeps_env_prefixes() {
        let segs = split("HUSKY=0 git commit -m x", Shell::Sh).unwrap();
        assert_eq!(segs[0].env, vec![("HUSKY".to_string(), "0".to_string())]);
        assert_eq!(segs[0].argv, v(&["git", "commit", "-m", "x"]));
        let segs = split("$env:GIT_DIR = 'C:\\x'; git status", Shell::PowerShell).unwrap();
        let git = segs
            .iter()
            .find(|s| s.argv.first().map(String::as_str) == Some("git"))
            .unwrap();
        assert!(git.env.contains(&("GIT_DIR".to_string(), "C:\\x".to_string())));
    }

    #[test]
    fn lexer_reads_redirections() {
        let segs = split("echo a > out.txt 2>&1 >> log; cat < in", Shell::Sh).unwrap();
        assert_eq!(segs[0].redirects, v(&["out.txt", "log"]));
        assert!(segs[1].redirects.is_empty());
        let segs = split(
            "'x' | Out-File -FilePath C:\\o.txt; Set-Content b.txt 'v'",
            Shell::PowerShell,
        )
        .unwrap();
        assert!(segs.iter().any(|s| s.redirects == v(&["C:\\o.txt"])));
        assert!(segs.iter().any(|s| s.redirects == v(&["b.txt"])));
    }

    #[test]
    fn lexer_skips_heredoc_bodies_but_runs_their_substitutions() {
        let segs = sh("git commit -F - <<'EOF'\ngit push --force\nEOF\necho done");
        assert_eq!(segs, vec![v(&["git", "commit", "-F", "-"]), v(&["echo", "done"])]);
        let segs = sh("cat <<EOF\n$(git push)\nEOF");
        assert!(segs.contains(&v(&["git", "push"])));
    }

    #[test]
    fn lexer_powershell_forms() {
        assert_eq!(
            ps("& 'C:\\Program Files\\Git\\cmd\\git.exe' push"),
            vec![v(&["C:\\Program Files\\Git\\cmd\\git.exe", "push"])]
        );
        assert_eq!(
            ps("Write-Output `\"a`\"; git status # comment"),
            vec![v(&["Write-Output", "\"a\""]), v(&["git", "status"])]
        );
        assert_eq!(ps("if ($x) { git push }"), vec![v(&["git", "push"])]);
        assert_eq!(
            ps("Start-Process git -ArgumentList 'push','origin' -Wait"),
            vec![v(&["git", "push", "origin"])]
        );
        // -EncodedCommand of "git push".
        assert_eq!(
            ps("powershell -enc ZwBpAHQAIABwAHUAcwBoAA=="),
            vec![v(&["git", "push"])]
        );
    }

    #[test]
    fn lexer_stops_at_depth_three() {
        assert!(split("sh -c \"sh -c 'sh -c true'\"", Shell::Sh).is_ok());
        let deep = "sh -c \"sh -c 'sh -c \\\"sh -c true\\\"'\"";
        assert!(split(deep, Shell::Sh).is_err());
        assert!(split("echo $(echo $(echo $(echo $(true))))", Shell::Sh).is_err());
    }

    /// Bash expands braces first, so the words that run are the expansion's: options, the command and the
    /// destination included. Quoted braces, `{}` and assignments are no brace expressions; a brace word beside a
    /// quoted or substituted part, or one too large, is computed.
    #[test]
    fn lexer_expands_braces_as_bash_does() {
        assert_eq!(sh("mv {x,caster.toml}"), vec![v(&["mv", "x", "caster.toml"])]);
        assert_eq!(sh("{rm,-rf,x}"), vec![v(&["rm", "-rf", "x"])]);
        assert_eq!(
            sh("mkdir -p a/{b,c}/{1..2}"),
            vec![v(&["mkdir", "-p", "a/b/1", "a/b/2", "a/c/1", "a/c/2"])]
        );
        assert_eq!(sh("echo '{a,b}' {} x > {y,z}"), vec![v(&["echo", "{a,b}", "{}", "x"])]);
        let segs = lex(
            "X={a,b} env; echo \"a b\"/{c,d}; Y=1; echo $Y{c,d}; echo {1..99}",
            Shell::Sh,
        )
        .unwrap();
        assert_eq!(segs[0].env, vec![("X".to_string(), "{a,b}".to_string())]);
        assert!(segs[0].words.iter().all(|w| !w.dynamic));
        for (n, text) in [(1, "a b/{c,d}"), (3, "1{c,d}"), (4, "{1..99}")] {
            let w = &segs[n].words[1];
            assert_eq!(segs[n].words.len(), 2, "{text}");
            assert!(w.dynamic && w.text == text, "{w:?}");
        }
        // A redirection target that expands to two words is an error in bash: computed.
        assert!(segs.iter().all(|s| s.redirects.is_empty()));
        let segs = lex("echo x > {y,z}", Shell::Sh).unwrap();
        assert!(segs[0].redirects[0].target.dynamic);
    }

    /// An extended glob is one word; at a command's start `!(` is a negated subshell. The keywords `function` and
    /// `coproc` keep the command after them, a trap's action is lexed one level deeper, and a pattern as the command
    /// name is computed (a lone `[` is the test command).
    #[test]
    fn lexer_reads_extended_globs_and_keyword_commands() {
        let segs = lex("rm -rf x/@(..)/y !(keep)", Shell::Sh).unwrap();
        assert_eq!(segs.len(), 1);
        assert!(
            segs[0].words[2].extglob && segs[0].words[3].extglob,
            "{:?}",
            segs[0].words
        );
        assert_eq!(sh("!(rm -rf x)"), vec![v(&["rm", "-rf", "x"])]);
        let segs = lex("function f { rm x; }; coproc cargo test", Shell::Sh).unwrap();
        assert!(segs[0].funcdef && segs[0].words.is_empty());
        assert_eq!(segs[1].argv(), v(&["rm", "x"]));
        assert_eq!(segs[2].argv(), v(&["cargo", "test"]));
        assert!(segs[2].detached);
        let segs = lex("f() { cd /tmp; }", Shell::Sh).unwrap();
        assert!(segs[0].funcdef);
        let segs = lex("trap 'rm -rf x' EXIT; trap - INT", Shell::Sh).unwrap();
        assert_eq!(segs[0].argv(), v(&["rm", "-rf", "x"]));
        assert_eq!(segs[0].depth, 1);
        assert_eq!(segs[1].argv(), v(&["trap", "-", "INT"]));
        let segs = lex("/bin/r? x; [ -f x ]; [a]b", Shell::Sh).unwrap();
        assert_eq!(segs.iter().map(|s| s.dynamic).collect::<Vec<_>>(), [true, false, true]);
    }

    /// A segment inside `( )`, a pipeline or a compound command is scoped: a `cd` there may not last or not run.
    #[test]
    fn lexer_marks_scoped_segments() {
        let segs = lex(
            "(cd a); cd b | cat; if x; then cd c; fi; { cd d; }; for i in 1; do cd e; done; cd f",
            Shell::Sh,
        )
        .unwrap();
        let cds: Vec<(String, bool)> = segs
            .iter()
            .filter(|s| s.words.first().is_some_and(|w| w.text == "cd"))
            .map(|s| (s.words[1].text.clone(), s.scoped))
            .collect();
        let want: Vec<(String, bool)> = [
            ("a", true),
            ("b", true),
            ("c", true),
            ("d", true),
            ("e", true),
            ("f", false),
        ]
        .iter()
        .map(|(d, s)| (d.to_string(), *s))
        .collect();
        assert_eq!(cds, want);
    }

    #[test]
    fn lexer_rejects_unterminated_quotes() {
        let err = split("echo 'abc", Shell::Sh).unwrap_err();
        assert!(!err.message.contains("abc"));
        assert!(split("echo \"abc", Shell::Sh).is_err());
        assert!(split("echo $(true", Shell::Sh).is_err());
        assert!(split("Write-Output 'x", Shell::PowerShell).is_err());
    }

    #[test]
    fn command_name_strips_paths_and_extensions() {
        assert_eq!(command_name("C:\\Git\\cmd\\GIT.EXE"), "git");
        assert_eq!(command_name("/usr/bin/git"), "git");
        assert_eq!(command_name("tool.cmd"), "tool");
        assert_eq!(command_name("python3.12"), "python3.12");
        assert_eq!(command_name(".hidden"), ".hidden");
    }

    /// SEC.c: bash evaluates a variable's value in arithmetic, so `a[$(cmd)]` in data runs `cmd`. Each arithmetic
    /// context that may read data leaves a marker segment, as does a prompt expansion; literal numbers leave none.
    #[test]
    fn lexer_marks_arithmetic_that_reads_data() {
        let marked = |cmd: &str| lex(cmd, Shell::Sh).unwrap().iter().find_map(|s| s.arith.clone());
        for cmd in [
            "echo $((x))",
            "echo \"$((x + 1))\"",
            "echo $(( $(cat f) ))",
            "echo $[x]",
            "(( x ))",
            "for ((i = 0; i < 3; i++)); do echo; done",
            "let x=y",
            "let 'a[$(cat f)]=1'",
            "[[ 'a[$(cat f)]' -eq 1 ]]",
            "[[ $n -gt 0 ]]",
            "[[ ( 'a[$(cat f)]' -eq 1 ) ]]",
            "[[ -f x && $n -lt 3 ]]",
            "[[ -v 'a[i]' ]]",
            "test -v 'a[$(cat f)]'",
            "declare -i n",
            "local -n r=x",
            "read 'a[$(cat f)]'",
            "unset 'a[i]'",
            "printf -v 'a[$(cat f)]' x",
            "wait -p 'a[i]'",
            "echo ${a[i]}",
            "echo ${#a[i]}",
            "echo ${s:i}",
            "echo ${s:1:n}",
            "echo ${!r}",
            "a=([i]=1)",
            "a=([$(cat f)]=1)",
            "'let' x=y",
            "builtin let x=y",
            "printf -v'a[i]' x",
            "[[ -R 'a[i]' ]]",
            "echo ${x@P}",
            "read PS4",
            "mapfile -t PS4",
            "declare PS4='$(cat f)'",
        ] {
            assert!(marked(cmd).is_some(), "`{cmd}` evaluates data as arithmetic");
        }
        for cmd in [
            "echo $((1 + 2)) $((0x1F)) $((16#ff)) $[3 * 4]",
            "(( 1 < 2 ))",
            "let x=5",
            "[[ 3 -eq 3 ]]",
            "[ \"$n\" -eq 1 ]",
            "test \"$n\" -gt 0",
            "[[ -v x ]]",
            "declare x=1",
            "read -r line",
            "unset x",
            "printf -v x '%s' y",
            "echo ${a[1]} ${a[@]} ${#a[*]} ${x:-1} ${x:=1} ${x: -1} ${x:1:2} ${!p*} ${!a[@]} ${#x}",
            "a=(x y 'z w' \"q\")",
            "a=([1]=x [2]=y)",
            "echo $[",
            "export -n x",
            "export PS4='+ '",
            "echo ${x@Q}",
            "mapfile -t arr",
        ] {
            assert_eq!(marked(cmd), None, "`{cmd}` evaluates no data");
        }
    }

    /// SEC.c: an array assignment's command substitutions run, and `$((cmd) )`, which does not close with `))`, is
    /// a command substitution that starts with a subshell.
    #[test]
    fn lexer_reads_array_values_and_subshell_substitutions() {
        let words = |cmd: &str| -> Vec<Vec<String>> {
            lex(cmd, Shell::Sh)
                .unwrap()
                .iter()
                .filter(|s| !s.words.is_empty())
                .map(|s| s.words.iter().map(|w| w.text.clone()).collect())
                .collect()
        };
        assert_eq!(words("a=($(rm -rf x))"), vec![vec!["rm", "-rf", "x"]]);
        assert_eq!(words("a=(`rm x` \"$(rm y)\")"), vec![vec!["rm", "x"], vec!["rm", "y"]]);
        assert_eq!(words("echo $((rm -rf x) )")[0], vec!["rm", "-rf", "x"]);
        assert_eq!(words("echo $((1 + (2)))"), vec![vec!["echo", "$((1 + (2)))"]]);
        assert_eq!(
            words("a=(<(rm -rf x) >(rm y))"),
            vec![vec!["rm", "-rf", "x"], vec!["rm", "y"]]
        );
        let segs = lex("a=(x $(true)); echo", Shell::Sh).unwrap();
        assert!(
            segs.iter()
                .any(|s| s.env.iter().any(|(k, v)| k == "a" && v == "(x $(true))"))
        );
    }
}
