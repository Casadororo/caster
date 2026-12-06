//! Briefs: parse, render, lint (`BR001` … `BR011`), acceptance lines (architecture §6.6, §8.2).
//!
//! The canonical layout is a title line `# <ID>: <title>`, the meta comment
//! `<!-- caster mode=FULL executor=claude effort=high -->`, then `## <Section>` blocks. A section's body is every
//! line up to the next `## ` heading outside a fenced block, kept verbatim, so [`render`] gives back the text
//! [`parse`] read. Prose before the first section is kept as a section with an empty name; blank lines there are
//! not kept.
//!
//! **`proof:` lines** (docs/design/specialists.md §7.3) name exam items the engine's proof step runs on the work:
//! `proof: <item> [<key>=<value>]...` ([`proof_line`]). They are data, never a command: `accept` runs only `run:`
//! lines. BR011 holds each line to its grammar and each value to the one the proof runner checks
//! ([`crate::exam::value_problem`]), and refuses one whose run can only fail: an item the exam has not armed, or one
//! that reads such an item through `from` ([`crate::exam::not_armed`]), unless the slice's class requires it. BR010
//! asks for a line per item the slice's class requires. Both read the exams of the integration head, which the caller
//! passes in [`LintCtx`].

use crate::FormatError;
use crate::exam;
use caster_contracts::config::BriefSection;
use caster_contracts::flow::{AcceptanceCheck, AcceptanceKind, Brief, BriefMode, BriefSectionText, LintFinding};
use caster_contracts::proof::ExamItem;
use regex::Regex;
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// Required section missing.
pub const BR001: &str = "BR001";
/// Over `max_words`.
pub const BR002: &str = "BR002";
/// No acceptance block.
pub const BR003: &str = "BR003";
/// No `run:` line.
pub const BR004: &str = "BR004";
/// No `entry:` line, when `require_entry_point_test` is set.
pub const BR005: &str = "BR005";
/// The code map lacks `path:line`.
pub const BR006: &str = "BR006";
/// The ID does not match the file name or the grammar.
pub const BR007: &str = "BR007";
/// A `run:` line uses the network, `git push`, `git config` or a credential path (§6.6).
pub const BR009: &str = "BR009";
/// An item the slice's class requires in its specialist's exam has no `proof:` line (specialists §7.3).
pub const BR010: &str = "BR010";
/// A `proof:` line is not `<item> [<key>=<value>]...`, names no item of an exam, sets a key that is no placeholder
/// of the item a value may set, or a value the proof runner refuses (specialists §7.3 step 5), or names an item that
/// is not armed, or reads one through `from`, that the slice's class does not require.
pub const BR011: &str = "BR011";

/// What the brief lint needs besides the brief and `[brief]`. It carries the ID check as a function and the exams'
/// items as data, so this crate does not depend on caster-core or read git.
#[non_exhaustive]
pub struct LintCtx<'a> {
    /// Whether a string is an ID of the project's grammar.
    pub is_id: &'a dyn Fn(&str) -> bool,
    /// The ID the brief's file name gives (BR007).
    pub file_id: Option<&'a str>,
    /// The items a `proof:` line may name, by name, from the exams at the integration head (BR011). `None`: not
    /// known here, so BR011 holds each line to its grammar and its values to [`exam::arg_value_ok`] only.
    pub items: Option<&'a BTreeMap<String, ExamItem>>,
    /// The items the slice's class requires in its specialist's exam at the integration head (BR010). `None`: the
    /// slice has no class, or its specialist no exam that can be used, and BR010 does not apply.
    pub required: Option<&'a [String]>,
}

impl<'a> LintCtx<'a> {
    pub fn new(is_id: &'a dyn Fn(&str) -> bool) -> Self {
        Self {
            is_id,
            file_id: None,
            items: None,
            required: None,
        }
    }
}

/// A `proof:` line's value ([`proof_line`]): the item it names and the value of each key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ProofLine {
    /// The item, `<specialist>.<name>`.
    pub item: String,
    /// The value of each placeholder key, as written; [`exam::value_problem`] says whether it may fill it.
    pub values: BTreeMap<String, String>,
}

/// The executor a brief names when its meta comment names none.
pub const DEFAULT_EXECUTOR: &str = "claude";

static META: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^<!--\s*caster\s+(.*?)\s*-->$").expect("meta"));
static TOUCHES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\s*(?:[-*+]\s+)?`?touches:\s*(.*)$").expect("touches"));
/// A `path:line` reference: a path with a `/`, `\` or `.`, a colon and a line number.
static PATH_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|[\s`(\[])(?:[A-Za-z]:)?[A-Za-z0-9_.\-/\\]*[/\\.][A-Za-z0-9_.\-/\\]*:[0-9]+").expect("path line")
});

/// Parses a brief. It fails only on an unterminated code fence, a meta comment with an unknown mode, and an
/// acceptance block line that is not `run:`, `entry:`, `bar:` or `proof:` (or has no value): acceptance lines are
/// run, so they must be unambiguous. Everything else is the lint's to report, a `proof:` line's grammar included.
pub fn parse(text: &str) -> Result<Brief, FormatError> {
    let norm = text.replace("\r\n", "\n");
    let body = norm.strip_suffix('\n').unwrap_or(&norm);
    let lines: Vec<&str> = if norm.is_empty() {
        Vec::new()
    } else {
        body.split('\n').collect()
    };

    let mut b = Brief::default();
    b.executor = DEFAULT_EXECUTOR.to_string();
    let mut sections: Vec<BriefSectionText> = Vec::new();
    let mut preamble: Option<BriefSectionText> = None;
    let mut fence: Option<OpenFence> = None;
    let mut seen_title = false;
    let mut seen_meta = false;
    let mut words = 0u32;

    for (i, &line) in lines.iter().enumerate() {
        let n = line_no(i);
        let in_section = !sections.is_empty();
        if let Some(f) = &fence {
            if f.closes(line) {
                fence = None;
            } else if f.acceptance
                && let Some(check) = acceptance_line(line, n)?
            {
                b.acceptance.push(check);
            }
            push_line(&mut sections, &mut preamble, line, n);
            continue;
        }
        if let Some(open) = OpenFence::open(line, n) {
            fence = Some(open);
            push_line(&mut sections, &mut preamble, line, n);
            continue;
        }
        if let Some(name) = section_heading(line) {
            sections.push(new_section(name, n));
            continue;
        }
        if !in_section {
            if !seen_title
                && preamble.is_none()
                && let Some(rest) = line.strip_prefix("# ")
            {
                let (id, title) = split_title(rest);
                b.id = id;
                b.title = title;
                seen_title = true;
                continue;
            }
            if !seen_meta
                && preamble.is_none()
                && let Some(m) = META.captures(line.trim())
            {
                read_meta(&mut b, &m[1], n)?;
                seen_meta = true;
                continue;
            }
            if preamble.is_none() && line.trim().is_empty() {
                continue;
            }
        }
        if let Some(m) = TOUCHES.captures(line) {
            b.touches.extend(split_touches(&m[1]));
        }
        if !is_comment_line(line) {
            words += count_words(line);
        }
        push_line(&mut sections, &mut preamble, line, n);
    }
    if let Some(f) = fence {
        return Err(FormatError::Syntax {
            line: f.line,
            message: "unterminated code fence".into(),
        });
    }
    if let Some(p) = preamble
        && !p.body.trim().is_empty()
    {
        b.sections.push(p);
    }
    b.sections.extend(sections);
    b.words = words;
    Ok(b)
}

/// The brief in its canonical layout: the title line, the meta comment and the sections.
pub fn render(b: &Brief) -> String {
    let mut out = String::new();
    out.push_str("# ");
    out.push_str(&b.id);
    if !b.title.is_empty() {
        out.push_str(": ");
        out.push_str(&b.title);
    }
    out.push('\n');
    out.push_str("<!-- caster mode=");
    out.push_str(mode_word(b.mode));
    if !b.executor.is_empty() {
        out.push_str(" executor=");
        out.push_str(&b.executor);
    }
    if !b.effort.is_empty() {
        out.push_str(" effort=");
        out.push_str(&b.effort);
    }
    out.push_str(" -->\n");
    for s in &b.sections {
        if !s.name.is_empty() {
            out.push_str("## ");
            out.push_str(&s.name);
            out.push('\n');
        }
        out.push_str(&s.body);
    }
    out
}

/// The section named `name`, compared without case.
pub fn section<'a>(b: &'a Brief, name: &str) -> Option<&'a BriefSectionText> {
    b.sections
        .iter()
        .find(|s| !s.name.is_empty() && s.name.eq_ignore_ascii_case(name.trim()))
}

/// Lints a parsed brief with the rules `BR001` … `BR011` (architecture §8.2, specialists §7.3), in rule order.
pub fn lint(b: &Brief, cfg: &BriefSection, lc: &LintCtx) -> Vec<LintFinding> {
    let mut out = Vec::new();

    // BR001: required sections.
    for name in &cfg.sections {
        if section(b, name).is_none() {
            out.push(LintFinding::new(
                BR001,
                format!("required section `## {name}` is missing"),
                None,
            ));
        }
    }

    // BR002: word limit.
    if cfg.max_words > 0 && b.words > cfg.max_words {
        out.push(LintFinding::new(
            BR002,
            format!("{} prose words, over max_words {}", b.words, cfg.max_words),
            None,
        ));
    }

    // BR003, BR004, BR005: the acceptance block.
    match acceptance_block_line(b) {
        None => out.push(LintFinding::new(BR003, "no ```acceptance block", None)),
        Some(at) => {
            if !b.acceptance.iter().any(|c| c.kind == AcceptanceKind::Run) {
                out.push(LintFinding::new(
                    BR004,
                    "the acceptance block has no `run:` line",
                    Some(at),
                ));
            }
            if cfg.require_entry_point_test && !b.acceptance.iter().any(|c| c.kind == AcceptanceKind::Entry) {
                out.push(LintFinding::new(
                    BR005,
                    "the acceptance block has no `entry:` line naming a test through the real entry point",
                    Some(at),
                ));
            }
        }
    }

    // BR006: every code map entry points at `path:line`.
    if let Some(s) = section(b, "Code map") {
        let entries = code_map_entries(s);
        if entries.is_empty() {
            out.push(LintFinding::new(BR006, "the code map is empty", Some(s.line)));
        }
        for (line, text) in entries {
            if !PATH_LINE.is_match(&text) {
                out.push(LintFinding::new(
                    BR006,
                    "code map entry without a `path:line` reference",
                    Some(line),
                ));
            }
        }
    }

    // BR007: the ID.
    if b.id.is_empty() {
        out.push(LintFinding::new(
            BR007,
            "no ID: the first line must be `# <ID>: <title>`",
            Some(1),
        ));
    } else {
        if !(lc.is_id)(&b.id) {
            out.push(LintFinding::new(
                BR007,
                format!("`{}` is not an ID of the project's grammar", b.id),
                Some(1),
            ));
        }
        if let Some(f) = lc.file_id
            && f != b.id
        {
            out.push(LintFinding::new(
                BR007,
                format!("the title's ID `{}` does not match the file name's `{f}`", b.id),
                Some(1),
            ));
        }
    }

    // BR009: run lines are untrusted input.
    for c in &b.acceptance {
        if c.kind == AcceptanceKind::Run
            && let Some(why) = run_line_violation(&c.text)
        {
            out.push(LintFinding::new(BR009, format!("`run:` line {why}"), Some(c.line)));
        }
    }

    // BR010: every item the slice's class requires has a `proof:` line, whatever else the line holds (BR011's).
    if let Some(required) = lc.required {
        let named: Vec<&str> = b
            .acceptance
            .iter()
            .filter(|c| c.kind == AcceptanceKind::Proof)
            .filter_map(|c| c.text.split_whitespace().next())
            .collect();
        let mut missing: Vec<&str> = Vec::new();
        for r in required.iter().map(|r| r.trim()) {
            if !r.is_empty() && !named.contains(&r) && !missing.contains(&r) {
                missing.push(r);
            }
        }
        let at = acceptance_block_line(b);
        for r in missing {
            out.push(LintFinding::new(
                BR010,
                format!("the slice's class requires the exam item `{r}`: add the line `proof: {r}`"),
                at,
            ));
        }
    }

    // BR011: `proof:` lines are data for the engine, held to the runner's grammar.
    for c in b.acceptance.iter().filter(|c| c.kind == AcceptanceKind::Proof) {
        for why in proof_line_problems(&c.text, lc.items, lc.required) {
            out.push(LintFinding::new(BR011, format!("`proof:` line {why}"), Some(c.line)));
        }
    }
    out
}

/// A `proof:` line's value read as `<item> [<key>=<value>]...`: words split on whitespace, the first the item
/// (`<specialist>.<name>`, [`exam::item_specialist`], at most [`PROOF_WORD_MAX`] characters), each other one
/// `key=value` split at its first `=`, the key `[a-z][a-z0-9_]*` and a value, no key twice. What is wrong with it
/// otherwise, in words. Whether the item exists and the values may fill its placeholders is BR011's, with the exams
/// ([`LintCtx::items`]).
pub fn proof_line(text: &str) -> Result<ProofLine, String> {
    let mut words = text.split_whitespace();
    let Some(item) = words.next() else {
        return Err("names no item".into());
    };
    if item.chars().count() > PROOF_WORD_MAX {
        return Err(format!("names an item of over {PROOF_WORD_MAX} characters"));
    }
    if exam::item_specialist(item).is_none() {
        return Err(format!(
            "names {:?}, which is no item name (`<specialist>.<name>`)",
            shown(item)
        ));
    }
    let mut line = ProofLine {
        item: item.to_string(),
        values: BTreeMap::new(),
    };
    for w in words {
        let Some((k, v)) = w.split_once('=').filter(|(k, v)| is_key(k) && !v.is_empty()) else {
            return Err(format!("holds {:?}, which is not `key=value`", shown(w)));
        };
        if line.values.insert(k.to_string(), v.to_string()).is_some() {
            return Err(format!("sets {:?} twice", shown(k)));
        }
    }
    Ok(line)
}

/// The `proof:` lines of a brief's text, in order: each line of its acceptance block of kind `proof` ([`acceptance`])
/// read with [`proof_line`]. A line that does not read so is kept whole as its item, with no values, so the proof's
/// item selection refuses it (`caster_core::proof::select`) rather than drop it. A brief that does not parse has
/// none. The engine's proof step and the merge's `PROOF_MISSING` read a brief's lines through it.
pub fn proof_lines(text: &str) -> Vec<ProofLine> {
    let Ok(brief) = parse(text) else {
        return Vec::new();
    };
    acceptance(&brief)
        .iter()
        .filter(|c| c.kind == AcceptanceKind::Proof)
        .map(|c| {
            proof_line(&c.text).unwrap_or_else(|_| ProofLine {
                item: c.text.trim().to_string(),
                values: BTreeMap::new(),
            })
        })
        .collect()
}

/// What BR011 finds on one `proof:` line, each in words: its grammar ([`proof_line`]), each value outside
/// [`exam::arg_value_ok`], and, with the exams' items, an item none of them defines, a value [`exam::value_problem`]
/// refuses (a key that is no placeholder of the item a value may set, a scene not among the item's), or a run that
/// can only fail: the item, or one it reads through `from`, is not armed ([`exam::not_armed`]). The proof reads the
/// exam at the integration head, never the lane's, so no commit of the slice can arm it: the run would end
/// `not_armed` at every lane head and block the slice. An item the slice's class requires (`required`) is exempt:
/// BR010 asks for its line, and the class selects it whatever the brief says.
fn proof_line_problems(
    text: &str,
    items: Option<&BTreeMap<String, ExamItem>>,
    required: Option<&[String]>,
) -> Vec<String> {
    let line = match proof_line(text) {
        Ok(l) => l,
        Err(why) => return vec![why],
    };
    let Some(items) = items else {
        return line
            .values
            .iter()
            .filter(|(_, v)| !exam::arg_value_ok(v))
            .map(|(k, v)| {
                format!(
                    "{}: {k} {:?} is not a value ([a-z0-9][a-z0-9._=-]*)",
                    line.item,
                    shown(v)
                )
            })
            .collect();
    };
    let Some(item) = items.get(&line.item) else {
        return vec![format!(
            "names `{}`, which no usable exam at the integration head defines",
            line.item
        )];
    };
    let mut out: Vec<String> = line
        .values
        .iter()
        .filter_map(|(k, v)| exam::value_problem(item, k, v))
        .map(|why| format!("{}: {why}", line.item))
        .collect();
    if !required.is_some_and(|r| r.iter().any(|r| r.trim() == line.item)) {
        out.extend(unarmed_chain(&line.item, item, items));
    }
    out
}

/// Why a run of `name` (`item`) can only fail: it, or an item it reads through `from` down the chain, is not armed
/// ([`exam::not_armed`]). The chain stops at a name the exam does not define or one already seen (the exam lint
/// refuses both, EX012).
fn unarmed_chain(name: &str, item: &ExamItem, items: &BTreeMap<String, ExamItem>) -> Option<String> {
    let leave = "its run can only fail, since the proof reads the exam at the integration head and no commit of \
                 this slice arms it: leave the line out (the exam's own slice arms the item)";
    if let Some(why) = exam::not_armed(item) {
        return Some(format!(
            "names `{name}`, which the exam has not armed yet ({why}): {leave}"
        ));
    }
    let mut seen = vec![name.to_string()];
    let mut at = item;
    loop {
        let from = at.from.trim();
        if from.is_empty() || seen.iter().any(|s| s == from) {
            return None;
        }
        let source = items.get(from)?;
        if let Some(why) = exam::not_armed(source) {
            return Some(format!(
                "names `{name}`, which reads `{from}` through `from`, and the exam has not armed `{from}` yet \
                 ({why}): {leave}"
            ));
        }
        seen.push(from.to_string());
        at = source;
    }
}

/// The most characters of a `proof:` line's item, and of a key.
pub const PROOF_WORD_MAX: usize = 100;

/// Whether `k` is a key of a `proof:` line: `[a-z][a-z0-9_]*`, at most 40 characters.
fn is_key(k: &str) -> bool {
    k.len() <= 40
        && k.bytes().next().is_some_and(|c| c.is_ascii_lowercase())
        && k.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

/// A word of a `proof:` line as a message shows it: at most 40 characters.
fn shown(s: &str) -> String {
    s.chars().take(40).collect()
}

/// The brief's acceptance checks (`run:`, `entry:`, `bar:` and `proof:` lines).
pub fn acceptance(b: &Brief) -> &[AcceptanceCheck] {
    &b.acceptance
}

/// Why a `run:` line is refused by BR009, or `None` when it passes: it uses the network (`curl`, `wget`,
/// `Invoke-WebRequest`, `ssh`, `scp`, `nc`, a URL, a package install, a fetching git command), runs `git push` or
/// `git config`, or names a credential path or store. The check errs toward refusal; `accept` additionally runs
/// each line through the merger's policy before spawning it (§8.3).
pub fn run_line_violation(line: &str) -> Option<String> {
    let lower = line.to_lowercase().replace('\\', "/");
    if URL.is_match(&lower) {
        return Some("uses the network (a URL)".into());
    }
    if let Some(m) = NET_MARKERS.iter().find(|m| lower.contains(*m)) {
        return Some(format!("uses the network (`{}`)", m.trim_end_matches('(')));
    }
    if let Some(label) = credential_path(&lower) {
        return Some(format!("names a credential path (`{label}`)"));
    }
    let words = shell_words(&lower);
    for (i, w) in words.iter().enumerate() {
        let Word::Text(w) = w else { continue };
        let base = basename(w);
        let rest = &words[i + 1..];
        if NET_COMMANDS.contains(&base) || base.starts_with("ssh-") {
            return Some(format!("uses the network (`{base}`)"));
        }
        if CRED_COMMANDS.contains(&base) {
            return Some(format!("reads a credential store (`{base}`)"));
        }
        if base == "security" && simple_command(rest).any(|a| a.contains("password") || a.contains("keychain")) {
            return Some("reads a credential store (`security`)".into());
        }
        if (base == "git" || base == "hub")
            && let Some(why) = git_violation(rest)
        {
            return Some(why);
        }
        if base == "pacman" {
            return Some("installs packages (`pacman`)".into());
        }
        if let Some((_, verbs)) = INSTALLERS.iter().find(|(tool, _)| *tool == base)
            && let Some(sub) = subcommand(rest, ARG_OPTS)
            && verbs.contains(&sub)
        {
            return Some(format!("installs packages (`{base} {sub}`)"));
        }
    }
    None
}

// ---------------------------------------------------------------------------------------------------------------
// Parsing helpers.

fn line_no(i: usize) -> u32 {
    u32::try_from(i + 1).unwrap_or(u32::MAX)
}

/// An open fenced block: its character, its length, the line it opened on, and whether it is the acceptance
/// block.
struct OpenFence {
    ch: char,
    len: usize,
    line: u32,
    acceptance: bool,
}

impl OpenFence {
    fn open(line: &str, n: u32) -> Option<Self> {
        let t = line.trim_start_matches(' ');
        if line.len() - t.len() > 3 {
            return None;
        }
        let ch = t.chars().next().filter(|c| *c == '`' || *c == '~')?;
        let len = t.chars().take_while(|c| *c == ch).count();
        if len < 3 {
            return None;
        }
        let info = t[len..].trim();
        if ch == '`' && info.contains('`') {
            return None;
        }
        let acceptance = info
            .split_whitespace()
            .next()
            .is_some_and(|w| w.eq_ignore_ascii_case("acceptance"));
        Some(Self {
            ch,
            len,
            line: n,
            acceptance,
        })
    }

    fn closes(&self, line: &str) -> bool {
        let t = line.trim_start_matches(' ');
        if line.len() - t.len() > 3 {
            return false;
        }
        let t = t.trim_end();
        t.len() >= self.len && t.chars().all(|c| c == self.ch)
    }
}

/// The name of a `## Name` heading.
fn section_heading(line: &str) -> Option<&str> {
    let name = line.strip_prefix("## ")?.trim();
    (!name.is_empty()).then_some(name)
}

fn new_section(name: &str, line: u32) -> BriefSectionText {
    let mut s = BriefSectionText::default();
    s.name = name.to_string();
    s.line = line;
    s
}

fn push_line(sections: &mut [BriefSectionText], preamble: &mut Option<BriefSectionText>, line: &str, n: u32) {
    let target = match sections.last_mut() {
        Some(s) => s,
        None => preamble.get_or_insert_with(|| new_section("", n)),
    };
    target.body.push_str(line);
    target.body.push('\n');
}

/// `# G1-S2: Parse the config file` → (`G1-S2`, `Parse the config file`). Without a colon after the first word,
/// the first word is the ID.
fn split_title(rest: &str) -> (String, String) {
    let rest = rest.trim();
    if let Some((id, title)) = rest.split_once(':')
        && !id.trim().is_empty()
        && !id.trim().contains(char::is_whitespace)
    {
        return (id.trim().to_string(), title.trim().to_string());
    }
    match rest.split_once(char::is_whitespace) {
        Some((id, title)) => (id.trim_end_matches(':').to_string(), title.trim().to_string()),
        None => (rest.trim_end_matches(':').to_string(), String::new()),
    }
}

fn read_meta(b: &mut Brief, attrs: &str, n: u32) -> Result<(), FormatError> {
    for pair in attrs.split_whitespace() {
        let Some((k, v)) = pair.split_once('=') else { continue };
        let v = v.trim_matches(|c| c == '"' || c == '\'');
        match k.to_ascii_lowercase().as_str() {
            "mode" => {
                b.mode = match v.to_ascii_uppercase().as_str() {
                    "FULL" => BriefMode::Full,
                    "SPIKE" => BriefMode::Spike,
                    _ => {
                        return Err(FormatError::Syntax {
                            line: n,
                            message: format!("mode `{v}` is not FULL or SPIKE"),
                        });
                    }
                }
            }
            "executor" => b.executor = v.to_string(),
            "effort" => b.effort = v.to_string(),
            _ => {}
        }
    }
    Ok(())
}

fn mode_word(m: BriefMode) -> &'static str {
    match m {
        BriefMode::Spike => "SPIKE",
        _ => "FULL",
    }
}

fn acceptance_line(line: &str, n: u32) -> Result<Option<AcceptanceCheck>, FormatError> {
    let t = line.trim();
    if t.is_empty() || t.starts_with('#') {
        return Ok(None);
    }
    let bad = || FormatError::Syntax {
        line: n,
        message: "acceptance lines are `run:`, `entry:`, `bar:` or `proof:`".into(),
    };
    let (k, v) = t.split_once(':').ok_or_else(bad)?;
    let kind = match k.trim().to_ascii_lowercase().as_str() {
        "run" => AcceptanceKind::Run,
        "entry" => AcceptanceKind::Entry,
        "bar" => AcceptanceKind::Bar,
        "proof" => AcceptanceKind::Proof,
        _ => return Err(bad()),
    };
    let v = v.trim();
    if v.is_empty() {
        return Err(FormatError::Syntax {
            line: n,
            message: format!("empty `{}:` line", k.trim().to_ascii_lowercase()),
        });
    }
    let mut check = AcceptanceCheck::default();
    check.kind = kind;
    check.text = v.to_string();
    check.line = n;
    Ok(Some(check))
}

fn split_touches(v: &str) -> Vec<String> {
    v.replace('`', "")
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"))
        .map(str::to_string)
        .collect()
}

fn is_comment_line(line: &str) -> bool {
    let t = line.trim();
    t.starts_with("<!--") && t.ends_with("-->")
}

/// Words of prose: whitespace-separated tokens with a letter or a digit.
fn count_words(line: &str) -> u32 {
    let n = line
        .split_whitespace()
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .count();
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The line of the first acceptance fence, if the brief has one.
fn acceptance_block_line(b: &Brief) -> Option<u32> {
    for s in &b.sections {
        let first = if s.name.is_empty() { s.line } else { s.line + 1 };
        let mut fence: Option<OpenFence> = None;
        for (k, line) in s.body.lines().enumerate() {
            let n = first + u32::try_from(k).unwrap_or(u32::MAX);
            match &fence {
                Some(f) => {
                    if f.closes(line) {
                        fence = None;
                    }
                }
                None => {
                    if let Some(open) = OpenFence::open(line, n) {
                        if open.acceptance {
                            return Some(n);
                        }
                        fence = Some(open);
                    }
                }
            }
        }
    }
    None
}

/// The code map's entries with their first line: list items, or unindented lines, with indented continuation
/// lines joined to the entry above. Fenced blocks are skipped.
fn code_map_entries(s: &BriefSectionText) -> Vec<(u32, String)> {
    let mut out: Vec<(u32, String)> = Vec::new();
    let mut fence: Option<OpenFence> = None;
    for (k, line) in s.body.lines().enumerate() {
        let n = s.line + 1 + u32::try_from(k).unwrap_or(u32::MAX);
        if let Some(f) = &fence {
            if f.closes(line) {
                fence = None;
            }
            continue;
        }
        if let Some(open) = OpenFence::open(line, n) {
            fence = Some(open);
            continue;
        }
        if line.trim().is_empty() || is_comment_line(line) {
            continue;
        }
        let indented = line.starts_with("  ") || line.starts_with('\t');
        let t = line.trim_start();
        let item = t.starts_with("- ") || t.starts_with("* ") || t.starts_with("+ ") || starts_numbered(t);
        match out.last_mut() {
            Some(last) if indented && !item => {
                last.1.push(' ');
                last.1.push_str(t);
            }
            _ => out.push((n, t.to_string())),
        }
    }
    out
}

fn starts_numbered(t: &str) -> bool {
    let digits = t.chars().take_while(char::is_ascii_digit).count();
    digits > 0 && t[digits..].starts_with(". ")
}

// ---------------------------------------------------------------------------------------------------------------
// BR009.

static URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:https?|ftps?|sftp|ssh|git|wss?|scp|rsync|smb|telnet)://|\bgit@[a-z0-9.\-]+:").expect("url")
});

/// Substrings of a lowercased line that use the network from inside an interpreter or the shell.
const NET_MARKERS: &[&str] = &[
    "/dev/tcp/",
    "/dev/udp/",
    "net.webclient",
    "net.webrequest",
    "net.http",
    "net.sockets",
    "urllib.request",
    "urlopen(",
    "http.client",
    "requests.get(",
    "requests.post(",
    "socket.create_connection",
];

/// Commands that use the network by themselves.
const NET_COMMANDS: &[&str] = &[
    "curl",
    "wget",
    "invoke-webrequest",
    "iwr",
    "invoke-restmethod",
    "irm",
    "ssh",
    "sshpass",
    "scp",
    "sftp",
    "nc",
    "ncat",
    "netcat",
    "telnet",
    "ftp",
    "tftp",
    "socat",
    "rsync",
    "aria2c",
    "bitsadmin",
    "start-bitstransfer",
    "gh",
    "glab",
    "npx",
    "pnpx",
    "bunx",
    "uvx",
    "install-module",
    "install-package",
    "install-script",
    "update-module",
    "save-module",
];

/// Commands that read a credential store.
const CRED_COMMANDS: &[&str] = &["cmdkey", "vaultcmd", "secret-tool", "get-storedcredential"];

/// Package managers and the subcommands that fetch packages.
const INSTALLERS: &[(&str, &[&str])] = &[
    (
        "npm",
        &[
            "install", "i", "in", "ins", "inst", "insta", "instal", "isnt", "isnta", "isntal", "isntall", "add", "ci",
            "update", "up", "upgrade", "exec", "x", "publish", "login", "adduser",
        ],
    ),
    (
        "pnpm",
        &[
            "add", "install", "i", "update", "up", "upgrade", "dlx", "publish", "login", "fetch",
        ],
    ),
    ("yarn", &["add", "install", "upgrade", "up", "dlx", "publish", "login"]),
    ("bun", &["add", "install", "i", "update", "x", "publish"]),
    ("pip", &["install", "download"]),
    ("pip3", &["install", "download"]),
    ("pipx", &["install", "run", "inject", "upgrade"]),
    ("uv", &["add", "sync", "tool"]),
    ("poetry", &["add", "install", "update"]),
    ("conda", &["install", "create", "update", "upgrade"]),
    ("mamba", &["install", "create", "update", "upgrade"]),
    ("micromamba", &["install", "create", "update"]),
    ("gem", &["install", "update", "fetch", "push"]),
    ("bundle", &["install", "update", "add"]),
    ("go", &["install", "get"]),
    (
        "cargo",
        &[
            "install", "add", "update", "fetch", "binstall", "publish", "login", "search", "owner", "yank",
        ],
    ),
    ("rustup", &["install", "update", "toolchain", "target", "component"]),
    ("apt", &["install", "update", "upgrade", "reinstall"]),
    ("apt-get", &["install", "update", "upgrade", "reinstall"]),
    ("yum", &["install", "update", "upgrade", "reinstall"]),
    ("dnf", &["install", "update", "upgrade", "reinstall"]),
    ("zypper", &["install", "in", "update", "up"]),
    ("apk", &["add", "update", "upgrade"]),
    ("brew", &["install", "update", "upgrade", "reinstall", "tap"]),
    ("choco", &["install", "update", "upgrade"]),
    ("winget", &["install", "update", "upgrade"]),
    ("scoop", &["install", "update"]),
    ("snap", &["install", "refresh"]),
    ("dotnet", &["add", "tool", "nuget", "restore"]),
    ("nuget", &["install", "restore", "push"]),
    ("composer", &["install", "require", "update", "global"]),
    ("deno", &["install", "add"]),
    ("docker", &["pull", "push", "login", "search"]),
    ("podman", &["pull", "push", "login", "search"]),
    ("helm", &["install", "upgrade", "pull", "push", "repo"]),
];

/// Options of package managers that take the next word as their value.
const ARG_OPTS: &[&str] = &[
    "--prefix",
    "-c",
    "-C",
    "--cwd",
    "--dir",
    "--manifest-path",
    "--filter",
    "-F",
    "-w",
    "--workspace",
    "--config",
    "--registry",
    "--userconfig",
    "--globalconfig",
    "--project",
    "--directory",
];

/// git's global options that take the next word as their value.
const GIT_ARG_OPTS: &[&str] = &[
    "-c",
    "-C",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "--config-env",
    "--super-prefix",
    "--attr-source",
];

/// Credential paths and stores, matched on a lowercased line with forward slashes.
static CREDENTIAL_PATHS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    let edge = r#"(?:^|[\s"'=:~/(])"#;
    let end = r#"(?:/|$|[\s"')])"#;
    [
        (format!(r"{edge}\.ssh{end}"), ".ssh"),
        (r"\bid_(?:rsa|dsa|ecdsa|ed25519)\b".into(), "ssh key"),
        (format!(r"{edge}\.aws{end}"), ".aws"),
        (format!(r"{edge}\.azure{end}"), ".azure"),
        (r"[._]netrc\b".into(), ".netrc"),
        (r"\.git-credentials".into(), ".git-credentials"),
        (r"credential\.helper".into(), "credential.helper"),
        (r"\.npmrc\b".into(), ".npmrc"),
        (r"\.pypirc\b".into(), ".pypirc"),
        (r"\.pgpass\b".into(), ".pgpass"),
        (r"\.vault-token\b".into(), ".vault-token"),
        (r"\.docker/config\.json".into(), ".docker/config.json"),
        (r"\.kube/config|\bkubeconfig\b".into(), "kube config"),
        (r"gh/hosts\.yml".into(), "gh hosts.yml"),
        (r"\.gnupg\b".into(), ".gnupg"),
        (r"\.password-store\b".into(), ".password-store"),
        (r"\.cargo/credentials".into(), ".cargo/credentials"),
        (r"\.gem/credentials".into(), ".gem/credentials"),
        (
            r"\.config/gcloud|application_default_credentials".into(),
            "gcloud credentials",
        ),
        (format!(r"{edge}\.claude(?:\.json)?{end}"), ".claude"),
        (r"\bkeychain\b".into(), "keychain"),
        (r"/etc/shadow\b".into(), "/etc/shadow"),
        (
            r#"(?:^|[\s"'=:~/(._-])credentials?(?:\.[a-z]+)?(?:$|[\s"'/)])"#.into(),
            "credentials file",
        ),
        (format!(r"{edge}\.env(?:\.[a-z0-9_-]+)?{end}"), ".env"),
        (r"\.(?:pem|p12|pfx|ppk|jks|keystore|key)\b".into(), "key file"),
        (r"\bsecrets?\.(?:toml|ya?ml|json)\b".into(), "secrets file"),
    ]
    .into_iter()
    .map(|(re, label)| (Regex::new(&re).expect("credential path"), label))
    .collect()
});

fn credential_path(lower: &str) -> Option<&'static str> {
    CREDENTIAL_PATHS
        .iter()
        .find(|(re, _)| re.is_match(lower))
        .map(|(_, label)| *label)
}

/// A word of a shell line, or a command boundary (`;`, `&`, `|`, parentheses, braces, newline).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Word {
    Text(String),
    Boundary,
}

/// The words of a line, split at whitespace, quotes, backticks and redirections; command separators become
/// boundaries. Quoted text is scanned as words too, so `sh -c "curl …"` is seen.
fn shell_words(line: &str) -> Vec<Word> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let flush = |cur: &mut String, out: &mut Vec<Word>| {
        if !cur.is_empty() {
            out.push(Word::Text(std::mem::take(cur)));
        }
    };
    for c in line.chars() {
        match c {
            ';' | '&' | '|' | '(' | ')' | '{' | '}' | '\n' => {
                flush(&mut cur, &mut out);
                if out.last() != Some(&Word::Boundary) {
                    out.push(Word::Boundary);
                }
            }
            c if c.is_whitespace() || matches!(c, '\'' | '"' | '`' | '<' | '>') => flush(&mut cur, &mut out),
            c => cur.push(c),
        }
    }
    flush(&mut cur, &mut out);
    out
}

/// The command name of a word: the last path component without an executable extension.
fn basename(w: &str) -> &str {
    let b = w.rsplit('/').next().unwrap_or(w);
    [".exe", ".cmd", ".bat", ".com", ".ps1"]
        .iter()
        .find_map(|ext| b.strip_suffix(ext))
        .unwrap_or(b)
}

/// The words up to the next command boundary.
fn simple_command(rest: &[Word]) -> impl Iterator<Item = &str> {
    rest.iter()
        .take_while(|w| **w != Word::Boundary)
        .filter_map(|w| match w {
            Word::Text(t) => Some(t.as_str()),
            Word::Boundary => None,
        })
}

/// The first word that is not an option, skipping the value of an option in `arg_opts`.
fn subcommand<'a>(rest: &'a [Word], arg_opts: &[&str]) -> Option<&'a str> {
    let mut it = simple_command(rest);
    while let Some(w) = it.next() {
        if w.starts_with('-') {
            if arg_opts.iter().any(|o| o.eq_ignore_ascii_case(w)) {
                it.next();
            }
            continue;
        }
        return Some(w);
    }
    None
}

fn git_violation(rest: &[Word]) -> Option<String> {
    let sub = subcommand(rest, GIT_ARG_OPTS)?;
    let after: Vec<&str> = simple_command(rest).skip_while(|w| *w != sub).skip(1).collect();
    match sub {
        "push" => Some("runs `git push`".into()),
        "config" => Some("runs `git config`".into()),
        "clone" | "fetch" | "pull" | "ls-remote" | "send-email" | "daemon" => {
            Some(format!("uses the network (`git {sub}`)"))
        }
        "remote"
            if after.iter().any(|a| {
                matches!(
                    *a,
                    "add" | "set-url" | "update" | "prune" | "set-head" | "show" | "get-url"
                )
            }) =>
        {
            Some("uses the network (`git remote`)".into())
        }
        "submodule" if after.iter().any(|a| matches!(*a, "update" | "add" | "sync" | "init")) => {
            Some("uses the network (`git submodule`)".into())
        }
        "archive" if after.iter().any(|a| a.starts_with("--remote")) => {
            Some("uses the network (`git archive --remote`)".into())
        }
        s if s.starts_with("credential") => Some("reads a credential store (`git credential`)".into()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brief_shell_words_split_at_separators() {
        let w = shell_words("cd x && sh -c \"git push\"");
        let texts: Vec<String> = w
            .iter()
            .map(|w| match w {
                Word::Text(t) => t.clone(),
                Word::Boundary => "|".into(),
            })
            .collect();
        assert_eq!(texts, ["cd", "x", "|", "sh", "-c", "git", "push"]);
    }

    #[test]
    fn brief_basename_drops_dirs_and_extensions() {
        assert_eq!(basename("/usr/bin/curl"), "curl");
        assert_eq!(basename("c:/tools/curl.exe"), "curl");
        assert_eq!(basename("git"), "git");
    }

    #[test]
    fn brief_title_split() {
        assert_eq!(split_title("G1-S2: Parse it"), ("G1-S2".into(), "Parse it".into()));
        assert_eq!(split_title("G1-S2 Parse it"), ("G1-S2".into(), "Parse it".into()));
        assert_eq!(split_title("G1-S2"), ("G1-S2".into(), String::new()));
        assert_eq!(split_title("Some words: here"), ("Some".into(), "words: here".into()));
    }
}
