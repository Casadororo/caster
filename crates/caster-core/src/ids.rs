//! The structural ID grammar and the known-ID set (architecture §3.2).
//!
//! `[ids] track` and `step` are written in a small pattern subset that compiles to both a Rust regex and the
//! POSIX ERE that `git log -E --grep` needs, so the two always accept the same IDs:
//!
//! - allowed: literals, `[...]` classes with ranges, `( | )` groups, and the quantifiers `? * + {m} {m,n}`;
//! - rejected: `.`, `\d`, `\w` and every other escape of a letter or digit, `(?`, anchors, backreferences,
//!   lookaround, negated classes, non-ASCII characters, whitespace and patterns that match the empty string.
//!
//! Every pattern is ASCII, so `[A-Z]` means the same to the Rust regex (code points) and to git running under
//! `LC_ALL=C` (bytes). Token boundaries are `[^A-Za-z0-9]` on both sides, in both forms.

use caster_contracts::config::IdsSection;
use caster_contracts::ids::SliceId;
use caster_contracts::{CasterError, ErrorCode};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The largest repetition bound the subset accepts (POSIX `RE_DUP_MAX`).
const MAX_REPEAT: u32 = 255;

/// The token boundary of both compiled forms.
const BOUNDARY: &str = "[^A-Za-z0-9]";

/// A compiled ID grammar.
#[derive(Debug, Clone)]
pub struct IdGrammar {
    track: Pattern,
    step: Pattern,
    separator: String,
    step_required: bool,
    /// A whole ID as a Rust regex fragment, with no anchors and no capture groups.
    id_src: String,
    /// `^(?P<track>T)(?:S(?P<step>P))?$`.
    whole: Regex,
    /// `^(?:P)$`: a bare step, the short form of an ID.
    step_whole: Regex,
    /// A whole ID between token boundaries.
    token: Regex,
    /// A whole ID, or else a bare step, between token boundaries.
    token_or_short: Regex,
    ere: String,
    review_key: Vec<KeySeg>,
}

impl Default for IdGrammar {
    /// The grammar of the default `[ids]` section.
    fn default() -> Self {
        Self::from_cfg(&IdsSection::default()).expect("the default [ids] section compiles")
    }
}

impl IdGrammar {
    /// Compiles `[ids]`. A pattern outside the subset, an empty separator or a bad `review_key` is
    /// `CONFIG_INVALID`, naming the key.
    pub fn from_cfg(c: &IdsSection) -> Result<Self, CasterError> {
        let track = Pattern::parse(&c.track).map_err(|m| invalid("ids.track", &m))?;
        let step = Pattern::parse(&c.step).map_err(|m| invalid("ids.step", &m))?;
        if c.separator.is_empty() {
            return Err(invalid(
                "ids.separator",
                "must not be empty: an empty separator makes track and step ambiguous",
            ));
        }
        if c.separator.chars().any(char::is_control) {
            return Err(invalid("ids.separator", "must not contain control characters"));
        }
        let review_key = parse_review_key(&c.review_key).map_err(|m| invalid("ids.review_key", &m))?;

        let (t, p) = (track.rust(), step.rust());
        let s = regex::escape(&c.separator);
        let (full, whole) = if c.step_required {
            (
                format!("(?:{t}){s}(?:{p})"),
                format!("^(?P<track>{t}){s}(?P<step>{p})$"),
            )
        } else {
            (
                format!("(?:{t})(?:{s}(?:{p}))?"),
                format!("^(?P<track>{t})(?:{s}(?P<step>{p}))?$"),
            )
        };
        let token = format!("(?:^|{BOUNDARY})(?P<id>{full})(?:{BOUNDARY}|$)");
        let token_or_short = format!("(?:^|{BOUNDARY})(?:(?P<id>{full})|(?P<short>{p}))(?:{BOUNDARY}|$)");
        let compile = |key: &str, rx: &str| {
            Regex::new(rx).map_err(|e| invalid(key, &format!("does not compile: {}", first_line(&e.to_string()))))
        };

        let (te, pe) = (track.ere(), step.ere());
        let se = ere_literal(&c.separator);
        let ere = if c.step_required {
            format!("(^|{BOUNDARY})({te}){se}({pe})({BOUNDARY}|$)")
        } else {
            format!("(^|{BOUNDARY})({te})({se}({pe}))?({BOUNDARY}|$)")
        };

        Ok(Self {
            whole: compile("ids.track", &whole)?,
            step_whole: compile("ids.step", &format!("^(?:{p})$"))?,
            token: compile("ids.track", &token)?,
            token_or_short: compile("ids.step", &token_or_short)?,
            ere,
            id_src: full,
            track,
            step,
            separator: c.separator.clone(),
            step_required: c.step_required,
            review_key,
        })
    }

    /// The ID `s` is, when it matches the grammar exactly.
    pub fn parse(&self, s: &str) -> Option<SliceId> {
        let c = self.whole.captures(s)?;
        let track = c.name("track")?.as_str().to_string();
        let step = c.name("step").map(|m| m.as_str().to_string());
        Some(SliceId::new(s, track, step))
    }

    pub fn is_id(&self, s: &str) -> bool {
        self.whole.is_match(s)
    }

    /// Whether `s` is a bare step (the short form of an ID with that step).
    pub fn is_step(&self, s: &str) -> bool {
        self.step_whole.is_match(s)
    }

    /// Every candidate in `text`, in order, between token boundaries. Candidates only: consumers use
    /// [`Ids::find_known`].
    pub fn find_all<'a>(&self, text: &'a str) -> Vec<&'a str> {
        let mut out = Vec::new();
        scan(&self.token, text, |tok| out.push(tok));
        out
    }

    /// A natural sort key: the track (digit runs zero-padded) with the step's leading non-digits, the step's
    /// first number, and the whole ID (digit runs zero-padded). `G28-E3 < G28-E3B < G28-E4 < G30-W9 < G30-W10`,
    /// and a track-only ID sorts before the stepped IDs of its track.
    pub fn sort_key(&self, id: &SliceId) -> (String, u64, String) {
        let step = id.step.as_deref().unwrap_or("");
        let prefix: String = step.chars().take_while(|c| !c.is_ascii_digit()).collect();
        let digits: String = step[prefix.len()..].chars().take_while(char::is_ascii_digit).collect();
        let n = if digits.is_empty() {
            0
        } else {
            digits.parse::<u64>().unwrap_or(u64::MAX)
        };
        (format!("{}\u{0}{prefix}", natural(&id.track)), n, natural(&id.raw))
    }

    /// The key a review is stored under, from `ids.review_key`. Characters outside `[A-Za-z0-9._-]` become `_`,
    /// as does a leading dot, so the key is always one safe file name.
    pub fn review_key(&self, id: &SliceId) -> String {
        let mut out = String::new();
        for seg in &self.review_key {
            match seg {
                KeySeg::Lit(s) => out.push_str(s),
                KeySeg::Ph(name, case) => {
                    let v = match name {
                        KeyName::Id => id.raw.as_str(),
                        KeyName::Track => id.track.as_str(),
                        KeyName::Step => id.step.as_deref().unwrap_or(""),
                    };
                    match case {
                        KeyCase::Keep => out.push_str(v),
                        KeyCase::Lower => out.push_str(&v.to_lowercase()),
                        KeyCase::Upper => out.push_str(&v.to_uppercase()),
                    }
                }
            }
        }
        let mut safe: String = out
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        if safe.starts_with('.') {
            safe.replace_range(0..1, "_");
        }
        if safe.is_empty() {
            safe.push('_');
        }
        safe
    }

    /// The grammar as a POSIX ERE, for `git log -E --grep` (run under `LC_ALL=C`):
    /// `(^|[^A-Za-z0-9])(T)(S(P))?([^A-Za-z0-9]|$)`.
    pub fn to_ere(&self) -> String {
        self.ere.clone()
    }

    /// Whether `id` matches a glob such as `G2-*` (`*`, `?`, `[...]` and `{a,b}`; case-sensitive). An invalid
    /// glob matches nothing.
    pub fn glob_match(&self, glob: &str, id: &SliceId) -> bool {
        globset::GlobBuilder::new(glob)
            .literal_separator(false)
            .build()
            .map(|g| g.compile_matcher().is_match(&id.raw))
            .unwrap_or(false)
    }

    /// The separator between track and step.
    pub fn separator(&self) -> &str {
        &self.separator
    }

    /// Whether every ID has a step.
    pub fn step_required(&self) -> bool {
        self.step_required
    }

    /// A whole ID as a Rust regex fragment (no anchors, no capture groups), for building other patterns such as
    /// the commit subject templates.
    pub fn id_regex(&self) -> &str {
        &self.id_src
    }

    /// The track pattern as a Rust regex fragment (no anchors, no capture groups).
    pub fn track_regex(&self) -> String {
        self.track.rust()
    }

    /// The step pattern as a Rust regex fragment (no anchors, no capture groups).
    pub fn step_regex(&self) -> String {
        self.step.rust()
    }

    /// The charter track of `id`, when it is a charter ID: `<TRACK>0` (a track ending in `0` that is not
    /// preceded by a digit, so `DOC0` but not `DOC10`) alone or with a step `S<n>`, `<TRACK>0-S<n>`
    /// (specialists §9.3). `None` for any other ID or text.
    pub fn charter_track_id(&self, id: &str) -> Option<String> {
        let id = self.parse(id)?;
        let t = id.track.as_str();
        if !charter_shaped(t) {
            return None;
        }
        if let Some(step) = id.step.as_deref() {
            numbered(step, 'S')?;
        }
        Some(t.to_string())
    }

    /// Whether `id` is a charter ID: see [`IdGrammar::charter_track_id`].
    pub fn is_charter_id(&self, id: &str) -> bool {
        self.charter_track_id(id).is_some()
    }

    /// Whether `id` is a control: a step `C<n>` of a charter track, `<TRACK>0-C<n>` (specialists §1.3, §6.3), a
    /// baseline rebuilt without the specialist's block.
    pub fn is_control_id(&self, id: &str) -> bool {
        self.parse(id)
            .is_some_and(|id| charter_shaped(&id.track) && id.step.as_deref().and_then(|s| numbered(s, 'C')).is_some())
    }
}

/// Whether a track is a charter track's shape: ending in `0` that is not preceded by a digit (`DOC0`, not `DOC10`).
fn charter_shaped(track: &str) -> bool {
    track
        .strip_suffix('0')
        .is_some_and(|stem| !stem.is_empty() && !stem.ends_with(|c: char| c.is_ascii_digit()))
}

/// The number of a step `<letter><digits>`, as written; `None` for any other step.
fn numbered(step: &str, letter: char) -> Option<&str> {
    let n = step.strip_prefix(letter)?;
    (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then_some(n)
}

/// The short form of an ID: its step, or the whole ID when it has none (`G28-E6B` -> `E6B`, `D1` -> `D1`).
pub fn short(id: &SliceId) -> &str {
    id.step.as_deref().unwrap_or(&id.raw)
}

/// Where known IDs come from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct KnownSources {
    /// IDs listed in the plan.
    pub plan: Vec<String>,
    /// Brief file names, without extension.
    pub briefs: Vec<String>,
    /// IDs named by commit trailers.
    pub trailers: Vec<String>,
    /// IDs recorded in the ledger.
    pub ledger: Vec<String>,
}

/// The known-ID set. A short ID shared by two slices names neither.
///
/// A token names a known slice when it is a known ID, or when it is the step of exactly one known ID (`E6B` for
/// `G28-E6B`). A known ID always names itself, even when it is also another ID's step.
#[derive(Debug, Clone, Default)]
pub struct Ids {
    known: BTreeMap<String, SliceId>,
    /// Step -> the one known ID with that step.
    short: HashMap<String, String>,
    /// Steps more than one known ID has.
    ambiguous: BTreeSet<String>,
}

impl Ids {
    /// The IDs of `src` that the grammar accepts; anything else (a brief named `README`) is dropped.
    pub fn from_sources(g: &IdGrammar, src: &KnownSources) -> Self {
        let mut ids = Self::default();
        for raw in src
            .plan
            .iter()
            .chain(&src.briefs)
            .chain(&src.trailers)
            .chain(&src.ledger)
        {
            if let Some(id) = g.parse(raw.trim()) {
                ids.insert(id);
            }
        }
        ids
    }

    /// Adds one known ID.
    pub fn insert(&mut self, id: SliceId) {
        if self.known.contains_key(&id.raw) {
            return;
        }
        if let Some(step) = id.step.clone()
            && !self.ambiguous.contains(&step)
        {
            match self.short.get(&step) {
                Some(full) if *full != id.raw => {
                    self.short.remove(&step);
                    self.ambiguous.insert(step);
                }
                Some(_) => {}
                None => {
                    self.short.insert(step, id.raw.clone());
                }
            }
        }
        self.known.insert(id.raw.clone(), id);
    }

    /// The known IDs `text` mentions, in order of first mention, once each.
    pub fn find_known(&self, g: &IdGrammar, text: &str) -> Vec<SliceId> {
        let mut out: Vec<SliceId> = Vec::new();
        scan(&g.token_or_short, text, |tok| {
            let hit = self
                .known
                .get(tok)
                .or_else(|| self.short.get(tok).and_then(|full| self.known.get(full)));
            if let Some(id) = hit
                && !out.iter().any(|o| o.raw == id.raw)
            {
                out.push(id.clone());
            }
        });
        out
    }

    pub fn contains(&self, id: &str) -> bool {
        self.known.contains_key(id)
    }

    /// The known ID with this raw form.
    pub fn get(&self, id: &str) -> Option<&SliceId> {
        self.known.get(id)
    }

    /// Whether more than one known ID has this step, so the step alone names none of them.
    pub fn is_ambiguous(&self, short: &str) -> bool {
        self.ambiguous.contains(short)
    }

    /// Every known ID, ordered by raw form.
    pub fn iter(&self) -> impl Iterator<Item = &SliceId> {
        self.known.values()
    }

    pub fn len(&self) -> usize {
        self.known.len()
    }

    pub fn is_empty(&self) -> bool {
        self.known.is_empty()
    }

    /// Pairs of known IDs whose review keys are equal ignoring case (`W_ID_CASE_COLLISION` on case-insensitive
    /// file systems). Each pair is ordered and the list is sorted.
    pub fn case_collisions(&self, g: &IdGrammar) -> Vec<(String, String)> {
        let mut by_key: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        for id in self.known.values() {
            by_key.entry(g.review_key(id).to_lowercase()).or_default().push(&id.raw);
        }
        let mut out = Vec::new();
        for raws in by_key.values() {
            for (i, a) in raws.iter().enumerate() {
                for b in &raws[i + 1..] {
                    let (x, y) = if a <= b { (a, b) } else { (b, a) };
                    out.push(((*x).to_string(), (*y).to_string()));
                }
            }
        }
        out.sort();
        out
    }
}

/// Calls `f` with every token a token regex matches (its `id` group, else its `short` group), left to right. The
/// boundary character after one token may lead the next, so the scan resumes at the token's end.
fn scan<'a>(rx: &Regex, text: &'a str, mut f: impl FnMut(&'a str)) {
    let mut at = 0;
    while at <= text.len() {
        let Some(c) = rx.captures_at(text, at) else {
            break;
        };
        let Some(m) = c.name("id").or_else(|| c.name("short")) else {
            break;
        };
        f(m.as_str());
        // Patterns never match the empty string, so a token always ends past `at`.
        at = m.end().max(at + 1);
        while at < text.len() && !text.is_char_boundary(at) {
            at += 1;
        }
    }
}

/// Digit runs zero-padded to 20 places, so string order is natural order.
fn natural(s: &str) -> String {
    fn flush(digits: &mut String, out: &mut String) {
        if digits.is_empty() {
            return;
        }
        let trimmed = digits.trim_start_matches('0');
        for _ in trimmed.len()..20 {
            out.push('0');
        }
        out.push_str(trimmed);
        digits.clear();
    }
    let mut out = String::with_capacity(s.len() + 20);
    let mut digits = String::new();
    for c in s.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
        } else {
            flush(&mut digits, &mut out);
            out.push(c);
        }
    }
    flush(&mut digits, &mut out);
    out
}

fn invalid(key: &str, msg: &str) -> CasterError {
    CasterError::new(ErrorCode::ConfigInvalid, format!("{key}: {msg}"))
        .with_run(&format!("caster config explain {key}"))
}

fn first_line(s: &str) -> &str {
    s.lines().find(|l| !l.trim().is_empty()).unwrap_or(s).trim()
}

// ---------------------------------------------------------------------------------------------------------------
// The pattern subset.

/// A parsed pattern: alternatives of sequences.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pattern {
    pub(crate) alts: Vec<Vec<Node>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Node {
    Lit(char),
    Class(Vec<ClassItem>),
    Group(Vec<Vec<Node>>),
    Repeat(Box<Node>, u32, Option<u32>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ClassItem {
    Char(char),
    Range(char, char),
}

/// The characters POSIX ERE defines a backslash escape for.
const ERE_SPECIAL: &[char] = &['\\', '.', '^', '$', '|', '?', '*', '+', '(', ')', '[', '{'];

impl Pattern {
    pub(crate) fn parse(src: &str) -> Result<Self, String> {
        if src.is_empty() {
            return Err("must not be empty".into());
        }
        if let Some(c) = src.chars().find(|c| !c.is_ascii() || c.is_ascii_control()) {
            return Err(format!("{c:?} is not allowed: patterns are printable ASCII"));
        }
        let chars: Vec<char> = src.chars().collect();
        let mut p = Parser { s: &chars, i: 0 };
        let alts = p.alts()?;
        if p.i < chars.len() {
            return Err(format!("unbalanced ')' at position {}", p.i + 1));
        }
        if alts_nullable(&alts) {
            return Err("matches the empty string; every ID needs at least one character".into());
        }
        Ok(Self { alts })
    }

    /// The Rust regex fragment (no anchors, no capture groups).
    pub(crate) fn rust(&self) -> String {
        alts_rust(&self.alts)
    }

    /// The POSIX ERE fragment.
    pub(crate) fn ere(&self) -> String {
        alts_ere(&self.alts)
    }
}

struct Parser<'a> {
    s: &'a [char],
    i: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }

    /// The 1-based position of the next character, for messages.
    fn pos(&self) -> usize {
        self.i + 1
    }

    /// Alternatives up to a `)` or the end.
    fn alts(&mut self) -> Result<Vec<Vec<Node>>, String> {
        let mut alts = vec![self.seq()?];
        while self.peek() == Some('|') {
            self.i += 1;
            alts.push(self.seq()?);
        }
        if alts.iter().any(Vec::is_empty) {
            return Err(format!("empty alternative near position {}", self.pos()));
        }
        Ok(alts)
    }

    fn seq(&mut self) -> Result<Vec<Node>, String> {
        let mut out: Vec<Node> = Vec::new();
        while let Some(c) = self.peek() {
            match c {
                '|' | ')' => break,
                '?' | '*' | '+' | '{' => {
                    let at = self.pos();
                    let (min, max) = self.quantifier()?;
                    let Some(last) = out.pop() else {
                        return Err(format!("quantifier at position {at} has nothing to repeat"));
                    };
                    if matches!(last, Node::Repeat(..)) {
                        return Err(format!(
                            "quantifier at position {at} follows another quantifier; lazy and stacked forms are not in the subset"
                        ));
                    }
                    out.push(Node::Repeat(Box::new(last), min, max));
                }
                _ => {
                    let atom = self.atom()?;
                    out.push(atom);
                }
            }
        }
        Ok(out)
    }

    fn atom(&mut self) -> Result<Node, String> {
        let at = self.pos();
        let c = self.peek().ok_or("unexpected end")?;
        self.i += 1;
        match c {
            '(' => {
                if self.peek() == Some('?') {
                    return Err(format!(
                        "'(?' at position {at}: flags, non-capturing and lookaround groups are not in the subset"
                    ));
                }
                let alts = self.alts()?;
                if self.peek() != Some(')') {
                    return Err(format!("unclosed '(' at position {at}"));
                }
                self.i += 1;
                Ok(Node::Group(alts))
            }
            '[' => self.class(at),
            '\\' => {
                let Some(n) = self.peek() else {
                    return Err("trailing '\\'".into());
                };
                if !n.is_ascii_punctuation() {
                    return Err(format!(
                        "'\\{n}' at position {at}: escapes such as \\d, \\w or \\1 are not in the subset; use a class such as [0-9]"
                    ));
                }
                self.i += 1;
                Ok(Node::Lit(n))
            }
            '.' => Err(format!(
                "'.' at position {at}: \"any character\" is not in the subset; use a class, or '\\.' for a dot"
            )),
            '^' | '$' => Err(format!("'{c}' at position {at}: anchors are not in the subset")),
            ']' | '}' => Err(format!(
                "unbalanced '{c}' at position {at}; write '\\{c}' for the character"
            )),
            c if c.is_ascii_whitespace() => Err(format!("whitespace at position {at}: an ID is one token")),
            c => Ok(Node::Lit(c)),
        }
    }

    fn class(&mut self, at: usize) -> Result<Node, String> {
        if self.peek() == Some('^') {
            return Err(format!("negated class at position {at} is not in the subset"));
        }
        let mut raw: Vec<char> = Vec::new();
        loop {
            match self.peek() {
                None => return Err(format!("unclosed '[' at position {at}")),
                Some(']') => {
                    self.i += 1;
                    break;
                }
                Some(c @ ('[' | '\\')) => {
                    return Err(format!(
                        "'{c}' inside the class at position {at} is not in the subset: nested classes and escapes differ between the dialects"
                    ));
                }
                Some(c) if c.is_ascii_whitespace() => {
                    return Err(format!("whitespace inside the class at position {at}"));
                }
                Some(c) => {
                    raw.push(c);
                    self.i += 1;
                }
            }
        }
        if raw.is_empty() {
            return Err(format!("empty class at position {at}"));
        }
        for pair in raw.windows(2) {
            if pair[0] == pair[1] && matches!(pair[0], '-' | '&' | '~') {
                return Err(format!(
                    "'{}{}' inside the class at position {at} is a set operation in Rust regex and not in the subset",
                    pair[0], pair[1]
                ));
            }
        }
        let mut items = Vec::new();
        let mut k = 0;
        while k < raw.len() {
            let c = raw[k];
            if k + 2 < raw.len() && raw[k + 1] == '-' {
                let hi = raw[k + 2];
                if c > hi {
                    return Err(format!("range {c}-{hi} at position {at} is reversed"));
                }
                items.push(ClassItem::Range(c, hi));
                k += 3;
            } else {
                items.push(ClassItem::Char(c));
                k += 1;
            }
        }
        Ok(Node::Class(items))
    }

    fn quantifier(&mut self) -> Result<(u32, Option<u32>), String> {
        let at = self.pos();
        let c = self.peek().ok_or("unexpected end")?;
        self.i += 1;
        match c {
            '?' => Ok((0, Some(1))),
            '*' => Ok((0, None)),
            '+' => Ok((1, None)),
            _ => {
                let mut body = String::new();
                loop {
                    match self.peek() {
                        None => return Err(format!("unclosed '{{' at position {at}")),
                        Some('}') => {
                            self.i += 1;
                            break;
                        }
                        Some(d) => {
                            body.push(d);
                            self.i += 1;
                        }
                    }
                }
                let num = |s: &str| -> Result<u32, String> {
                    if s.is_empty() || !s.chars().all(|c| c.is_ascii_digit()) {
                        return Err(format!(
                            "bad repetition '{{{body}}}' at position {at}; the subset has {{m}} and {{m,n}}"
                        ));
                    }
                    let n: u32 = s
                        .parse()
                        .map_err(|_| format!("repetition bound at position {at} is too large"))?;
                    if n > MAX_REPEAT {
                        return Err(format!("repetition bound {n} at position {at} is over {MAX_REPEAT}"));
                    }
                    Ok(n)
                };
                match body.split_once(',') {
                    None => {
                        let m = num(&body)?;
                        Ok((m, Some(m)))
                    }
                    Some((a, b)) => {
                        let (m, n) = (num(a)?, num(b)?);
                        if m > n {
                            return Err(format!("repetition {{{m},{n}}} at position {at} is reversed"));
                        }
                        Ok((m, Some(n)))
                    }
                }
            }
        }
    }
}

fn alts_nullable(alts: &[Vec<Node>]) -> bool {
    alts.iter().any(|seq| seq.iter().all(node_nullable))
}

fn node_nullable(n: &Node) -> bool {
    match n {
        Node::Lit(_) | Node::Class(_) => false,
        Node::Group(alts) => alts_nullable(alts),
        Node::Repeat(inner, min, _) => *min == 0 || node_nullable(inner),
    }
}

fn quant_text(min: u32, max: Option<u32>) -> String {
    match (min, max) {
        (0, Some(1)) => "?".into(),
        (0, None) => "*".into(),
        (1, None) => "+".into(),
        (m, None) => format!("{{{m},}}"),
        (m, Some(n)) if m == n => format!("{{{m}}}"),
        (m, Some(n)) => format!("{{{m},{n}}}"),
    }
}

/// A class, the same text in both dialects: only printable ASCII without `[`, `\` or a doubled `-`, `&`, `~`.
fn class_text(items: &[ClassItem]) -> String {
    let mut s = String::from("[");
    for it in items {
        match *it {
            ClassItem::Char(c) => s.push(c),
            ClassItem::Range(a, b) => {
                s.push(a);
                s.push('-');
                s.push(b);
            }
        }
    }
    s.push(']');
    s
}

fn alts_rust(alts: &[Vec<Node>]) -> String {
    alts.iter()
        .map(|seq| seq.iter().map(node_rust).collect::<String>())
        .collect::<Vec<_>>()
        .join("|")
}

fn node_rust(n: &Node) -> String {
    match n {
        Node::Lit(c) => regex::escape(&c.to_string()),
        Node::Class(items) => class_text(items),
        Node::Group(alts) => format!("(?:{})", alts_rust(alts)),
        Node::Repeat(inner, min, max) => format!("{}{}", node_rust(inner), quant_text(*min, *max)),
    }
}

fn alts_ere(alts: &[Vec<Node>]) -> String {
    alts.iter()
        .map(|seq| seq.iter().map(node_ere).collect::<String>())
        .collect::<Vec<_>>()
        .join("|")
}

fn node_ere(n: &Node) -> String {
    match n {
        Node::Lit(c) => ere_char(*c),
        Node::Class(items) => class_text(items),
        Node::Group(alts) => format!("({})", alts_ere(alts)),
        // A literal is one ASCII byte, a bracket expression or a group, so the quantifier binds to all of it.
        Node::Repeat(inner, min, max) => format!("{}{}", node_ere(inner), quant_text(*min, *max)),
    }
}

/// One literal character in POSIX ERE. The specials with a defined backslash escape take one; `]` and `}` go in
/// a bracket expression, where they are plain.
fn ere_char(c: char) -> String {
    match c {
        ']' => "[]]".into(),
        '}' => "[}]".into(),
        c if ERE_SPECIAL.contains(&c) => format!("\\{c}"),
        c => c.to_string(),
    }
}

/// A literal string in POSIX ERE. Multi-byte characters stay as their bytes, which git matches byte for byte.
fn ere_literal(s: &str) -> String {
    s.chars().map(ere_char).collect()
}

// ---------------------------------------------------------------------------------------------------------------
// The review key template.

#[derive(Debug, Clone, PartialEq, Eq)]
enum KeySeg {
    Lit(String),
    Ph(KeyName, KeyCase),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyName {
    Id,
    Track,
    Step,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyCase {
    Keep,
    Lower,
    Upper,
}

fn parse_review_key(t: &str) -> Result<Vec<KeySeg>, String> {
    let mut segs = Vec::new();
    let mut rest = t;
    while let Some(open) = rest.find('{') {
        if open > 0 {
            segs.push(KeySeg::Lit(rest[..open].to_string()));
        }
        let after = &rest[open + 1..];
        let close = after.find('}').ok_or_else(|| format!("unclosed '{{' in {t:?}"))?;
        let body = after[..close].trim();
        let (name, case) = match body.split_once('|') {
            Some((n, c)) => (n.trim(), c.trim()),
            None => (body, ""),
        };
        let name = match name {
            "id" => KeyName::Id,
            "track" => KeyName::Track,
            "step" => KeyName::Step,
            other => {
                return Err(format!(
                    "unknown placeholder {{{other}}}; the placeholders are {{id}}, {{track}} and {{step}}"
                ));
            }
        };
        let case = match case {
            "" => KeyCase::Keep,
            "lower" => KeyCase::Lower,
            "upper" => KeyCase::Upper,
            other => return Err(format!("unknown filter |{other}; the filters are |lower and |upper")),
        };
        segs.push(KeySeg::Ph(name, case));
        rest = &after[close + 1..];
    }
    if rest.contains('}') {
        return Err(format!("unbalanced '}}' in {t:?}"));
    }
    if !rest.is_empty() {
        segs.push(KeySeg::Lit(rest.to_string()));
    }
    let has = |n: KeyName| segs.iter().any(|s| matches!(s, KeySeg::Ph(x, _) if *x == n));
    if !has(KeyName::Id) && !(has(KeyName::Track) && has(KeyName::Step)) {
        return Err("must contain {id}, or both {track} and {step}, so that two slices never share a key".into());
    }
    Ok(segs)
}

#[cfg(test)]
mod tests;
