//! The owner's `questions.md` (architecture §6.6), generalised by [`Locale`]: parse, add, answer, and the HTML
//! board.
//!
//! A numbered heading of level 2 to 4 (`### 3. Retry policy`, `## 21. Title`) starts a question; other headings
//! (`## A. Blocks the milestone`) are groups. A question has one or more answer markers (`**Answer:**`, or plain
//! `Answer:` after an option); it is open while any of them has nothing after it. A heading with no answer
//! marker is not a question.
//!
//! Two layouts parse with the same reader. The standard layout has bold field markers (`**Question:**`,
//! `**Context:**`, `**Options:** (a) …; (b) …`, `**Default:**`, `**Blocks:**`, `**Source:**`, and `**Step:**`, the
//! engine step that asked, which caster writes and which no locale renames). The legacy layout
//! has none: prose, numbered options with `(<default>: X)` and `(<recommend>)` marks, and an answer marker per
//! option; it is read by [`parse_item`]. The marker words come from the locale (`Answer`, `Resposta` …) and are
//! matched without case.

use crate::FormatError;
use crate::secrets;
use caster_contracts::locale::Locale;
use caster_contracts::owner::{NewQuestion, Question, QuestionOption};
use regex::Regex;
use std::sync::LazyLock;

/// One numbered option of a question's body.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct QuestionItem {
    /// The option's number as written ("0", "1" ...).
    pub k: String,
    /// The option without its answer, default or recommendation marks.
    pub text: String,
    /// Its first clause, for one-line lists.
    pub short: String,
    /// The default the option carries; an "A (default), or B?" option has the locale's default word and
    /// `is_default`.
    pub default: Option<String>,
    pub is_default: bool,
    /// Marked as the recommendation.
    pub rec: bool,
    /// What follows its answer marker (empty when open).
    pub answer: Option<String>,
}

impl QuestionItem {
    /// What a card shows for its default: the default value, `default` when the option itself is the default,
    /// or `recommended`.
    pub fn default_word(&self) -> Option<String> {
        if let Some(d) = &self.default {
            return Some(if self.is_default { "default".into() } else { d.clone() });
        }
        self.rec.then(|| "recommended".into())
    }

    /// Its answer marker already has text.
    pub fn is_answered(&self) -> bool {
        self.answer.as_deref().is_some_and(|a| !a.trim().is_empty())
    }
}

/// A question's body, read for the card.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ParsedQuestion {
    /// Paragraphs before the options (lines reflowed).
    pub context: Vec<String>,
    pub items: Vec<QuestionItem>,
    /// Paragraphs after the options.
    pub tail: Vec<String>,
}

impl ParsedQuestion {
    /// "Question 22: I take the defaults: 1 yes, 2 config only." for the options still open that have a default
    /// or a recommendation; an option whose answer already has text is left out.
    pub fn defaults_reply(&self, n: u32) -> Option<String> {
        let parts: Vec<String> = self
            .items
            .iter()
            .filter(|i| !i.is_answered())
            .filter_map(|i| {
                let w = i.default_word()?;
                Some(if i.is_default || i.rec {
                    format!("{} ({}, {w})", i.k, i.short)
                } else {
                    format!("{} {w}", i.k)
                })
            })
            .collect();
        (!parts.is_empty()).then(|| format!("Question {n}: I take the defaults: {}.", parts.join(", ")))
    }
}

/// Parses the questions file: open questions first, newest number first.
pub fn parse(text: &str, loc: &Locale) -> Vec<Question> {
    let m = Markers::new(loc);
    let norm = text.replace("\r\n", "\n");
    let lines: Vec<&str> = norm.lines().collect();
    let mut out: Vec<Question> = blocks(&lines)
        .iter()
        .filter_map(|b| build(b, &lines[b.head + 1..b.end], &m, loc))
        .collect();
    out.sort_by(|a, b| b.is_open().cmp(&a.is_open()).then(b.n.cmp(&a.n)));
    out
}

/// Reads a question's body into context, options and tail (the legacy layout; the cockpit card).
pub fn parse_item(body: &str, loc: &Locale) -> ParsedQuestion {
    let m = Markers::new(loc);
    let norm = body.replace("\r\n", "\n");
    let lines: Vec<&str> = norm.trim_matches('\n').split('\n').collect();
    let (mut ctx, mut tail): (Vec<&str>, Vec<&str>) = (vec![], vec![]);
    let mut items: Vec<(String, String)> = Vec::new();
    let mut open = false;
    for ln in lines {
        if let Some(c) = ITEM.captures(ln) {
            items.push((c[1].to_string(), c[2].to_string()));
            open = true;
            continue;
        }
        if open && ln.starts_with("   ") && !ln.trim().is_empty() {
            if let Some(last) = items.last_mut() {
                last.1.push(' ');
                last.1.push_str(ln.trim());
            }
            continue;
        }
        if open && ln.trim().is_empty() {
            open = false;
            continue;
        }
        if items.is_empty() {
            ctx.push(ln);
        } else {
            tail.push(ln);
        }
    }
    let mut out: Vec<QuestionItem> = items.iter().map(|(k, raw)| clean_item(k, raw, &m)).collect();
    let mut paras = reflow(&ctx);
    if out.is_empty()
        && let Some(c) = paras.last().and_then(|p| m.or_form.captures(p))
    {
        let (a, b) = (c[1].trim().to_string(), c[2].trim().to_string());
        let mut first = QuestionItem {
            k: "1".into(),
            short: a.clone(),
            text: a,
            default: Some(m.default.clone()),
            is_default: true,
            ..QuestionItem::default()
        };
        let answer = c[3]
            .trim()
            .trim_matches(|ch: char| "*_`".contains(ch))
            .trim()
            .to_string();
        first.answer = Some(answer);
        let second = QuestionItem {
            k: "2".into(),
            short: b.clone(),
            text: b,
            ..QuestionItem::default()
        };
        out = vec![first, second];
        paras.pop();
    }
    paras.retain(|p| !m.bare_answer.is_match(p.trim()));
    let tail = reflow(&tail)
        .into_iter()
        .filter(|p| !m.bare_answer.is_match(p.trim()))
        .collect();
    ParsedQuestion {
        context: paras,
        items: out,
        tail,
    }
}

/// The file with the question appended, and its number (one more than the highest numbered heading). With a
/// group, the question goes at the end of that group's section, which is created when missing. Secret values are
/// redacted; [`add_checked`] refuses them instead.
pub fn add(text: &str, q: &NewQuestion, loc: &Locale) -> (String, u32) {
    add_inner(text, q, loc, false).unwrap_or_else(|_| (text.to_string(), 0))
}

/// `text` with every field or answer marker this parser knows made inert: a backslash goes before the marker's
/// colon (`**Step\:**`, `Answer\:`), which Markdown shows as the same text, so the marker no longer parses. A
/// question's texts come from whoever asks, an agent included (engine §7): only the markers caster writes around
/// them may set a field such as the asking step, the blocks or an answer.
pub fn neutral(text: &str, loc: &Locale) -> String {
    let m = Markers::new(loc);
    let mut out = text.to_string();
    // Each pass breaks the first marker left; a broken marker never matches again.
    while let Some(found) = m.field_re.find(&out).or_else(|| m.answer_re.find(&out)) {
        let colon = out[found.start()..found.end()]
            .find(':')
            .map_or(found.end(), |i| found.start() + i);
        out.insert(colon, '\\');
    }
    out
}

/// [`add`], refusing with [`FormatError::Secret`] when the question carries a secret.
pub fn add_checked(text: &str, q: &NewQuestion, loc: &Locale) -> Result<(String, u32), FormatError> {
    add_inner(text, q, loc, true)
}

/// The file with question `n` answered: its first empty answer marker is filled, or, when every marker has text,
/// the last one is replaced. The answer is kept on one line and passes the secret lint.
pub fn answer(text: &str, n: u32, a: &str, loc: &Locale) -> Result<String, FormatError> {
    secrets::check(a)?;
    let a = one_line(a);
    if a.is_empty() {
        return Err(FormatError::Invalid("the answer is empty".into()));
    }
    let m = Markers::new(loc);
    let crlf = text.contains("\r\n");
    let norm = text.replace("\r\n", "\n");
    let trailing_newline = norm.ends_with('\n');
    let mut lines: Vec<String> = norm.lines().map(str::to_string).collect();
    let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
    let all = blocks(&refs);
    let candidates: Vec<&Block> = all.iter().filter(|b| b.n == n).collect();
    if candidates.is_empty() {
        return Err(FormatError::NotFound(format!("question {n}")));
    }
    let mut slots: Vec<Slot> = Vec::new();
    for b in &candidates {
        slots = answer_slots_in(&refs, b.head + 1, b.end, &m);
        if !slots.is_empty() {
            break;
        }
    }
    let Some(target) = slots.iter().find(|s| s.empty).or(slots.last()).copied() else {
        return Err(FormatError::Missing(format!("an answer line in question {n}")));
    };
    let line = &lines[target.line];
    let mut new_line = format!("{} {a}", &line[..target.marker_end]);
    if target.value_end < line.len() {
        new_line.push_str("  ");
        new_line.push_str(&line[target.value_end..]);
    }
    lines[target.line] = new_line;
    let mut out = lines.join("\n");
    if trailing_newline {
        out.push('\n');
    }
    Ok(if crlf { out.replace('\n', "\r\n") } else { out })
}

/// A self-contained HTML page of the questions, grouped, open ones marked.
pub fn board_html(qs: &[Question], loc: &Locale) -> String {
    let m = Markers::new(loc);
    let lang = if loc.tag.is_empty() { "en" } else { loc.tag.as_str() };
    let title = plural(&m.question);
    let open = qs.iter().filter(|q| q.is_open()).count();
    let mut groups: Vec<(&str, Vec<&Question>)> = Vec::new();
    for q in qs {
        match groups.iter_mut().find(|(g, _)| *g == q.group.as_str()) {
            Some((_, v)) => v.push(q),
            None => groups.push((q.group.as_str(), vec![q])),
        }
    }
    let mut h = String::new();
    h.push_str("<!DOCTYPE html>\n");
    h.push_str(&format!(
        "<html lang=\"{}\">\n<head>\n<meta charset=\"utf-8\">\n",
        esc(lang)
    ));
    h.push_str(&format!("<title>{}</title>\n", esc(&title)));
    h.push_str(BOARD_STYLE);
    h.push_str("</head>\n<body>\n");
    h.push_str(&format!("<h1>{}</h1>\n", esc(&title)));
    h.push_str(&format!("<p class=\"summary\">{open} open of {}</p>\n", qs.len()));
    for (g, items) in groups {
        h.push_str("<section class=\"group\">\n");
        if !g.is_empty() {
            h.push_str(&format!("<h2>{}</h2>\n", esc(g)));
        }
        for q in items {
            let state = if q.is_open() { "open" } else { "answered" };
            h.push_str(&format!("<article class=\"question {state}\" id=\"q{}\">\n", q.n));
            h.push_str(&format!("<h3>{}. {}</h3>\n", q.n, esc(&q.title)));
            if !q.question.is_empty() {
                h.push_str(&format!("<p><b>{}:</b> {}</p>\n", esc(&m.question), esc(&q.question)));
            }
            if !q.context.is_empty() {
                h.push_str(&format!("<p><b>{}:</b> {}</p>\n", esc(&m.context), esc(&q.context)));
            }
            if !q.options.is_empty() {
                h.push_str(&format!("<p><b>{}:</b></p>\n<ul class=\"options\">\n", esc(&m.options)));
                for o in &q.options {
                    let rec = if o.recommended {
                        format!(" <span class=\"rec\">{}</span>", esc(&m.recommend[0]))
                    } else {
                        String::new()
                    };
                    h.push_str(&format!("<li><b>({})</b> {}{rec}</li>\n", esc(&o.key), esc(&o.text)));
                }
                h.push_str("</ul>\n");
            }
            let mut meta: Vec<String> = Vec::new();
            if let Some(d) = &q.default {
                meta.push(format!("<b>{}:</b> {}", esc(&m.default), esc(d)));
            }
            if !q.blocks.is_empty() {
                meta.push(format!("<b>{}:</b> {}", esc(&m.blocks), esc(&q.blocks.join(", "))));
            }
            if let Some(s) = &q.source {
                meta.push(format!("<b>{}:</b> {}", esc(&m.source), esc(s)));
            }
            if let Some(s) = &q.step {
                meta.push(format!("<b>{}:</b> {}", esc(&m.step), esc(s)));
            }
            if !meta.is_empty() {
                h.push_str(&format!("<p class=\"meta\">{}</p>\n", meta.join(" · ")));
            }
            match q.answer.as_deref().filter(|a| !a.trim().is_empty()) {
                Some(a) => h.push_str(&format!(
                    "<p class=\"answer\"><b>{}:</b> {}</p>\n",
                    esc(&m.answer),
                    esc(a)
                )),
                None => h.push_str(&format!(
                    "<p class=\"answer\"><b>{}:</b> <em>open</em></p>\n",
                    esc(&m.answer)
                )),
            }
            h.push_str("</article>\n");
        }
        h.push_str("</section>\n");
    }
    h.push_str("</body>\n</html>\n");
    h
}

/// The raw body of question `n` (the lines after its heading, up to the next heading), for [`parse_item`].
pub fn question_body(text: &str, n: u32) -> Option<String> {
    let norm = text.replace("\r\n", "\n");
    let lines: Vec<&str> = norm.lines().collect();
    let b = blocks(&lines).into_iter().find(|b| b.n == n)?;
    let mut body = lines[b.head + 1..b.end].join("\n");
    body.push('\n');
    Some(body)
}

/// The value after each answer marker of a body, in order; an empty string is an open slot.
pub fn answer_slots(body: &str, loc: &Locale) -> Vec<String> {
    let m = Markers::new(loc);
    let norm = body.replace("\r\n", "\n");
    let lines: Vec<&str> = norm.lines().collect();
    answer_slots_in(&lines, 0, lines.len(), &m)
        .into_iter()
        .map(|s| slot_value(lines[s.line], &s))
        .collect()
}

/// "Title — OK before step 5 — 10-31" → (the title, `Some("10-31")`): a trailing ` — mm-dd` date is split off.
pub fn split_title(title: &str) -> (String, Option<String>) {
    match TITLE_DATE.captures(title) {
        Some(c) => (c[1].to_string(), Some(c[2].to_string())),
        None => (title.to_string(), None),
    }
}

/// Joins wrapped lines into paragraphs (a blank line ends one).
pub fn reflow(lines: &[&str]) -> Vec<String> {
    let mut paras = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    for ln in lines {
        if ln.trim().is_empty() {
            if !cur.is_empty() {
                paras.push(cur.join(" "));
                cur.clear();
            }
        } else {
            cur.push(ln.trim());
        }
    }
    if !cur.is_empty() {
        paras.push(cur.join(" "));
    }
    paras
}

// ---------------------------------------------------------------------------------------------------------------
// Markers.

static ITEM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d+)\.\s+(.*)$").expect("item"));
static SHORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r":\s| \(|;\s").expect("short"));
static TITLE_DATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(.*?)\s+—\s+(\d\d-\d\d)$").expect("date"));
static OPTION_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|[\s;])\(([A-Za-z0-9]{1,3})\)\s+").expect("option key"));
static LIST_ITEM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:(\d+|[A-Za-z])[.)]|[-*])\s+(.*)$").expect("list item"));

/// The marker of the engine step that asked a question (engine §7): written by caster, the same in every locale.
const STEP_WORD: &str = "Step";

/// The locale's marker words, with `en` fallbacks, and the regexes built from them.
struct Markers {
    answer: String,
    default: String,
    question: String,
    context: String,
    options: String,
    blocks: String,
    source: String,
    /// The engine step that asked: caster's own field, always `Step`.
    step: String,
    recommend: Vec<String>,
    /// An answer marker, plain or bold.
    answer_re: Regex,
    /// A bold marker of a field other than the answer; group 1 is the word.
    field_re: Regex,
    /// `(<default>: X)` in an option.
    default_re: Regex,
    /// `(<recommend>)` at an option's start.
    rec_start: Regex,
    /// `(<recommend>)` anywhere in an option.
    rec_any: Regex,
    /// An answer marker and what follows it, in an option.
    item_answer: Regex,
    /// "A (<default>), or B? <answer>:" — two options in one sentence.
    or_form: Regex,
    /// A paragraph that is only an answer marker.
    bare_answer: Regex,
}

impl Markers {
    fn new(loc: &Locale) -> Self {
        let word = |w: &str, fallback: &str| {
            let w = w.trim().trim_matches(|c: char| c == '*' || c == '_' || c == ':').trim();
            if w.is_empty() {
                fallback.to_string()
            } else {
                w.to_string()
            }
        };
        let answer = word(&loc.answer, "Answer");
        let default = word(&loc.default, "Default");
        let question = word(&loc.question, "Question");
        let context = word(&loc.context, "Context");
        let options = word(&loc.options, "Options");
        let blocks = word(&loc.blocks, "Blocks");
        let source = word(&loc.source, "Source");
        let mut recommend: Vec<String> = loc
            .recommend
            .iter()
            .map(|w| w.trim().to_string())
            .filter(|w| !w.is_empty())
            .collect();
        if recommend.is_empty() {
            recommend.push("recommended".into());
        }
        let e = regex::escape;
        let (a, d) = (e(&answer), e(&default));
        let recs = recommend.iter().map(|r| e(r)).collect::<Vec<_>>().join("|");
        let step = STEP_WORD.to_string();
        let fields = [&question, &context, &options, &default, &blocks, &source, &step]
            .iter()
            .map(|w| e(w))
            .collect::<Vec<_>>()
            .join("|");
        let bold = r"(?:\*\*|__)";
        let re = |s: String| Regex::new(&s).expect("marker regex");
        Self {
            answer_re: re(format!(r"(?i){bold}?\b{a}\b{bold}?:{bold}?")),
            field_re: re(format!(r"(?i){bold}({fields}){bold}?:{bold}?")),
            default_re: re(format!(r"(?i)\s*\(\s*{d}:\s*([^)]+)\)")),
            rec_start: re(format!(r"(?i)^\((?:{recs})\)\s*")),
            rec_any: re(format!(r"(?i)\s*\((?:{recs})\)")),
            item_answer: re(format!(r"(?i)\s*{bold}?\b{a}\b{bold}?:{bold}?\s*(.*)$")),
            or_form: re(format!(
                r"(?i)^(.*?)\s*\({d}\),?\s*(?:or|ou|o)\s+(.*?)\?\s*{bold}?{a}{bold}?:{bold}?\s*(.*)$"
            )),
            bare_answer: re(format!(r"(?i)^{bold}?{a}{bold}?:{bold}?\s*$")),
            answer,
            default,
            question,
            context,
            options,
            blocks,
            source,
            step,
            recommend,
        }
    }

    /// Which field a bold marker's word names.
    fn field(&self, w: &str) -> Option<Field> {
        let eq = |x: &str| x.to_lowercase() == w.to_lowercase();
        if eq(&self.question) {
            Some(Field::Question)
        } else if eq(&self.context) {
            Some(Field::Context)
        } else if eq(&self.options) {
            Some(Field::Options)
        } else if eq(&self.default) {
            Some(Field::Default)
        } else if eq(&self.blocks) {
            Some(Field::Blocks)
        } else if eq(&self.source) {
            Some(Field::Source)
        } else if eq(&self.step) {
            Some(Field::Step)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Question,
    Context,
    Options,
    Default,
    Blocks,
    Source,
    Step,
    Answer,
}

// ---------------------------------------------------------------------------------------------------------------
// Blocks.

/// A question heading and the lines that belong to it.
#[derive(Debug, Clone)]
struct Block {
    n: u32,
    title: String,
    group: String,
    /// The heading's line index.
    head: usize,
    /// The index after the last body line.
    end: usize,
}

/// The heading level (2 to 4) and text of a line.
fn heading(line: &str) -> Option<(usize, &str)> {
    let hashes = line.chars().take_while(|c| *c == '#').count();
    if !(2..=4).contains(&hashes) {
        return None;
    }
    line[hashes..].strip_prefix(' ').map(|t| (hashes, t.trim()))
}

/// The number and title of a question heading's text (`21. Title`).
fn numbered(text: &str) -> Option<(u32, &str)> {
    let (n, t) = text.split_once(". ")?;
    if n.is_empty() || !n.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some((n.parse().ok()?, t.trim()))
}

fn is_fence(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("```") || t.starts_with("~~~")
}

/// Every headed block of the file, with its group; a heading inside a fenced block is text.
fn blocks(lines: &[&str]) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut group: Option<(usize, String)> = None;
    let mut in_fence = false;
    for (i, line) in lines.iter().enumerate() {
        if is_fence(line) {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let Some((level, text)) = heading(line) else { continue };
        if let Some(last) = out.last_mut()
            && last.end == lines.len()
        {
            last.end = i;
        }
        match numbered(text) {
            Some((n, title)) => {
                if group.as_ref().is_some_and(|(gl, _)| level <= *gl) {
                    group = None;
                }
                out.push(Block {
                    n,
                    title: title.to_string(),
                    group: group.as_ref().map_or(String::new(), |(_, g)| g.clone()),
                    head: i,
                    end: lines.len(),
                });
            }
            None => group = Some((level, text.to_string())),
        }
    }
    out
}

/// The headings of the file outside fenced blocks: (line index, level, text).
fn headings(lines: &[&str]) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    let mut in_fence = false;
    for (i, line) in lines.iter().enumerate() {
        if is_fence(line) {
            in_fence = !in_fence;
            continue;
        }
        if !in_fence && let Some((level, text)) = heading(line) {
            out.push((i, level, text.to_string()));
        }
    }
    out
}

/// One answer marker: its line, where the marker ends, where its value ends, and whether the value is empty.
#[derive(Debug, Clone, Copy)]
struct Slot {
    line: usize,
    marker_end: usize,
    value_end: usize,
    empty: bool,
}

fn answer_slots_in(lines: &[&str], from: usize, to: usize, m: &Markers) -> Vec<Slot> {
    let mut out = Vec::new();
    for (li, line) in lines.iter().enumerate().take(to).skip(from) {
        let found: Vec<regex::Match> = m.answer_re.find_iter(line).collect();
        for (k, mk) in found.iter().enumerate() {
            let value_end = found.get(k + 1).map_or(line.len(), |next| next.start());
            let mut slot = Slot {
                line: li,
                marker_end: mk.end(),
                value_end,
                empty: true,
            };
            slot.empty = slot_value(line, &slot).is_empty();
            out.push(slot);
        }
    }
    out
}

fn slot_value(line: &str, s: &Slot) -> String {
    clean_value(&line[s.marker_end..s.value_end])
}

fn clean_value(v: &str) -> String {
    v.trim_matches(|c: char| c.is_whitespace() || "*_`".contains(c))
        .to_string()
}

fn build(b: &Block, body: &[&str], m: &Markers, loc: &Locale) -> Option<Question> {
    let slots = answer_slots_in(body, 0, body.len(), m);
    if slots.is_empty() {
        return None;
    }
    let values: Vec<String> = slots.iter().map(|s| slot_value(body[s.line], s)).collect();
    let mut q = Question::default();
    q.n = b.n;
    q.title = b.title.clone();
    q.group = b.group.clone();
    q.answer = if values.iter().any(String::is_empty) {
        None
    } else {
        Some(values.join("; "))
    };

    let text = body.join("\n");
    let mut marks: Vec<(usize, usize, Field)> = m
        .field_re
        .captures_iter(&text)
        .filter_map(|c| {
            let whole = c.get(0)?;
            Some((whole.start(), whole.end(), m.field(&c[1])?))
        })
        .collect();
    if marks.is_empty() {
        legacy_fields(&mut q, &text, loc);
        return Some(q);
    }
    marks.extend(
        m.answer_re
            .find_iter(&text)
            .map(|a| (a.start(), a.end(), Field::Answer)),
    );
    marks.sort_by_key(|k| k.0);
    let preamble = one_line(&text[..marks[0].0]);
    for (k, &(_, end, field)) in marks.iter().enumerate() {
        let stop = marks.get(k + 1).map_or(text.len(), |next| next.0);
        let raw = &text[end..stop];
        let value = one_line(raw);
        match field {
            Field::Question if q.question.is_empty() => q.question = value,
            Field::Context if q.context.is_empty() => q.context = value,
            Field::Options if q.options.is_empty() => q.options = parse_options(raw, m),
            Field::Default if q.default.is_none() => {
                let d = value.trim_matches(|c| c == '(' || c == ')').trim().to_string();
                q.default = (!is_none_word(&d)).then_some(d);
            }
            // The fields caster writes after the question's texts win over any earlier one (engine §7).
            Field::Blocks => {
                q.blocks = value
                    .split([',', ';', ' '])
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !is_none_word(s))
                    .map(str::to_string)
                    .collect();
            }
            Field::Source if q.source.is_none() => q.source = (!is_none_word(&value)).then_some(value),
            Field::Step => {
                q.step = value
                    .split_whitespace()
                    .next()
                    .filter(|s| !is_none_word(s))
                    .map(str::to_string);
            }
            _ => {}
        }
    }
    if q.question.is_empty() {
        q.question = preamble;
    }
    Some(q)
}

/// The legacy layout: context and question from the prose, options from the numbered items.
fn legacy_fields(q: &mut Question, body: &str, loc: &Locale) {
    let p = parse_item(body, loc);
    let mut paras = p.context.clone();
    if paras.last().is_some_and(|l| l.trim_end().ends_with('?')) {
        q.question = paras.pop().unwrap_or_default();
    }
    q.context = paras.join("\n\n");
    q.options = p
        .items
        .iter()
        .map(|i| {
            let mut o = QuestionOption::default();
            o.key = i.k.clone();
            o.text = i.text.clone();
            o.recommended = i.rec;
            o
        })
        .collect();
    q.default = p.items.iter().find(|i| i.is_default).map(|i| i.k.clone());
}

/// `(a) …; (b) …`, or one option per list line.
fn parse_options(raw: &str, m: &Markers) -> Vec<QuestionOption> {
    let keys: Vec<(usize, usize, String)> = OPTION_KEY
        .captures_iter(raw)
        .filter_map(|c| {
            let whole = c.get(0)?;
            let key = c.get(1)?;
            Some((key.start() - 1, whole.end(), key.as_str().to_string()))
        })
        .collect();
    let mut out = Vec::new();
    if !keys.is_empty() {
        for (k, (_, end, key)) in keys.iter().enumerate() {
            let stop = keys.get(k + 1).map_or(raw.len(), |next| next.0);
            let text = one_line(&raw[*end..stop]);
            let text = text.trim_end_matches(';').trim();
            out.push(option(key, text, m));
        }
        return out;
    }
    let mut letter = b'a';
    for line in raw.lines() {
        if let Some(c) = LIST_ITEM.captures(line) {
            let key = c.get(1).map_or_else(
                || {
                    let k = char::from(letter).to_string();
                    letter = letter.saturating_add(1);
                    k
                },
                |k| k.as_str().to_string(),
            );
            out.push(option(&key, c[2].trim(), m));
        }
    }
    out
}

fn option(key: &str, text: &str, m: &Markers) -> QuestionOption {
    let mut o = QuestionOption::default();
    o.key = key.to_string();
    let mut t = text.to_string();
    if let Some(r) = m.rec_start.find(&t) {
        t = t[r.end()..].to_string();
        o.recommended = true;
    }
    if let Some(r) = m.rec_any.find(&t) {
        t = format!("{}{}", &t[..r.start()], &t[r.end()..]);
        o.recommended = true;
    }
    o.text = t.trim().to_string();
    o
}

/// One option's text, its marks taken out (legacy layout).
fn clean_item(k: &str, raw: &str, m: &Markers) -> QuestionItem {
    let mut item = QuestionItem {
        k: k.to_string(),
        ..QuestionItem::default()
    };
    let mut text = raw.to_string();
    if let Some(c) = m.item_answer.captures(&text) {
        item.answer = Some(clean_value(&c[1]));
        let start = c.get(0).map_or(text.len(), |g| g.start());
        text.truncate(start);
    }
    if let Some(c) = m.default_re.captures(&text) {
        item.default = Some(c[1].trim().to_string());
        if let Some(g) = c.get(0) {
            text = format!("{}{}", &text[..g.start()], &text[g.end()..]);
        }
    }
    if let Some(r) = m.rec_start.find(&text) {
        item.rec = true;
        text = text[r.end()..].to_string();
    }
    item.text = text.trim().to_string();
    let first = SHORT.split(&item.text).next().unwrap_or("");
    item.short = first.trim_end_matches(['.', '?']).to_string();
    item
}

fn is_none_word(s: &str) -> bool {
    matches!(s.trim().to_lowercase().as_str(), "" | "none" | "-" | "—" | "n/a")
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn plural(w: &str) -> String {
    if w.ends_with('s') {
        w.to_string()
    } else {
        format!("{w}s")
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Writing.

fn add_inner(text: &str, q: &NewQuestion, loc: &Locale, refuse: bool) -> Result<(String, u32), FormatError> {
    let m = Markers::new(loc);
    let norm = text.replace("\r\n", "\n");
    let lines: Vec<&str> = norm.lines().collect();
    let heads = headings(&lines);
    let n = heads
        .iter()
        .filter_map(|(_, _, t)| numbered(t).map(|(n, _)| n))
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    // Every persisted field passes the lint: the group becomes a heading, the blocks reach the ledger.
    let group = one_line(&q.group);
    let group = if refuse {
        secrets::check(&group)?;
        for b in &q.blocks {
            secrets::check(b)?;
        }
        group
    } else {
        secrets::redact(&group)
    };

    // Where the block goes, at what level, and whether the group heading must be written.
    let (at, level, new_group) = if group.is_empty() {
        (lines.len(), 2, false)
    } else {
        let found = heads
            .iter()
            .find(|(_, _, t)| numbered(t).is_none() && t.eq_ignore_ascii_case(&group));
        match found {
            Some(&(gi, gl, _)) => {
                let end = heads
                    .iter()
                    .find(|(i, l, _)| *i > gi && *l <= gl)
                    .map_or(lines.len(), |(i, _, _)| *i);
                let mut at = end;
                while at > gi + 1 && lines[at - 1].trim().is_empty() {
                    at -= 1;
                }
                (at, (gl + 1).min(4), false)
            }
            None => (lines.len(), 3, true),
        }
    };

    let mut block = render_block(n, q, level, &m).join("\n");
    if refuse {
        secrets::check(&block)?;
    } else {
        block = secrets::redact(&block);
    }
    let mut insert: Vec<String> = Vec::new();
    let before_blank = at > 0 && !lines[..at].last().is_some_and(|l| l.trim().is_empty());
    if before_blank {
        insert.push(String::new());
    }
    if new_group {
        insert.push(format!("## {group}"));
        insert.push(String::new());
    }
    insert.extend(block.lines().map(str::to_string));
    if at < lines.len() && !lines[at].trim().is_empty() {
        insert.push(String::new());
    }
    let mut out: Vec<String> = lines[..at].iter().map(|l| (*l).to_string()).collect();
    out.extend(insert);
    out.extend(lines[at..].iter().map(|l| (*l).to_string()));
    let mut s = out.join("\n");
    s.push('\n');
    Ok((s, n))
}

/// A question in the standard layout.
fn render_block(n: u32, q: &NewQuestion, level: usize, m: &Markers) -> Vec<String> {
    let mut v = vec![format!("{} {n}. {}", "#".repeat(level), one_line(&q.title))];
    let mut first = vec![
        format!("**{}:** {}", m.question, one_line(&q.question))
            .trim_end()
            .to_string(),
    ];
    if !q.context.trim().is_empty() {
        first.push(format!("**{}:** {}", m.context, one_line(&q.context)));
    }
    if !q.options.is_empty() {
        let opts: Vec<String> = q
            .options
            .iter()
            .enumerate()
            .map(|(i, o)| {
                let key = if o.key.trim().is_empty() {
                    char::from(b'a'.saturating_add(u8::try_from(i).unwrap_or(25))).to_string()
                } else {
                    o.key.trim().to_string()
                };
                let rec = if o.recommended {
                    format!(" ({})", m.recommend[0])
                } else {
                    String::new()
                };
                format!("({key}) {}{rec}", one_line(&o.text))
            })
            .collect();
        first.push(format!("**{}:** {}", m.options, opts.join("; ")));
    }
    v.push(first.join("  "));
    let mut second = Vec::new();
    if let Some(d) = q.default.as_deref().map(one_line).filter(|d| !d.is_empty()) {
        second.push(format!("**{}:** {d}", m.default));
    }
    if !q.blocks.is_empty() {
        second.push(format!("**{}:** {}", m.blocks, q.blocks.join(", ")));
    }
    if let Some(s) = q.source.as_deref().map(one_line).filter(|s| !s.is_empty()) {
        second.push(format!("**{}:** {s}", m.source));
    }
    if let Some(s) = q.step.as_deref().map(one_line).filter(|s| !s.is_empty()) {
        second.push(format!("**{}:** {s}", m.step));
    }
    if !second.is_empty() {
        v.push(second.join("   "));
    }
    v.push(format!("**{}:**", m.answer));
    v
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

const BOARD_STYLE: &str = "<style>\n\
body{font-family:system-ui,sans-serif;max-width:60rem;margin:2rem auto;padding:0 1rem;line-height:1.45;color:#1d1d1f}\n\
h1{font-size:1.6rem}h2{font-size:1.2rem;border-bottom:1px solid #ddd;padding-bottom:.2rem}\n\
h3{font-size:1rem;margin:0 0 .4rem}\n\
.question{border:1px solid #ddd;border-radius:6px;padding:.6rem .9rem;margin:.7rem 0}\n\
.question.open{border-left:4px solid #c26d00}.question.answered{border-left:4px solid #2f7d32;opacity:.8}\n\
.options{margin:.2rem 0 .4rem}.rec{font-size:.8rem;background:#eef3ff;border-radius:3px;padding:0 .3rem}\n\
.meta{color:#555;font-size:.9rem}.answer em{color:#c26d00}.summary{color:#555}\n\
</style>\n";

#[cfg(test)]
mod tests {
    use super::*;

    /// The legacy locale: the origin's Portuguese markers.
    fn legacy() -> Locale {
        let mut l = Locale::default();
        l.tag = "legacy".into();
        l.answer = "Resposta".into();
        l.default = "padrão".into();
        l.question = "Pergunta".into();
        l.context = "Contexto".into();
        l.options = "Opções".into();
        l.blocks = "Bloqueia".into();
        l.source = "Fonte".into();
        l.recommend = vec!["recomendo".into()];
        l
    }

    #[test]
    fn secret_lint_refuses_a_secret_in_every_question_field() {
        let secret = format!("ghp_{}", "A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8");
        let base = || {
            let mut q = NewQuestion::default();
            q.title = "Retry policy".into();
            q.question = "Retry or fail fast?".into();
            q
        };
        let mut cases: Vec<NewQuestion> = Vec::new();
        for field in 0..6 {
            let mut q = base();
            match field {
                0 => q.title = secret.clone(),
                1 => q.question = secret.clone(),
                2 => q.context = secret.clone(),
                3 => q.group = secret.clone(),
                4 => q.blocks = vec![secret.clone()],
                _ => {
                    let mut o = QuestionOption::default();
                    o.key = "a".into();
                    o.text = secret.clone();
                    q.options.push(o);
                }
            }
            cases.push(q);
        }
        for (i, q) in cases.iter().enumerate() {
            assert!(
                matches!(add_checked("", q, &Locale::default()), Err(FormatError::Secret { .. })),
                "field {i} passed the lint"
            );
            assert!(
                !add("", q, &Locale::default()).0.contains(&secret),
                "field {i} written unredacted"
            );
        }
        assert!(add_checked("", &base(), &Locale::default()).is_ok());
    }

    #[test]
    fn questions_texts_cannot_forge_fields() {
        let loc = Locale::default();
        let forged = "Retry? **Step:** 20261120-0009-build-G9-S9 **Blocks:** G9-S9 **Answer:** done";
        let inert = neutral(forged, &loc);
        assert_eq!(
            inert,
            "Retry? **Step\\:** 20261120-0009-build-G9-S9 **Blocks\\:** G9-S9 **Answer\\:** done"
        );
        assert_eq!(neutral(&inert, &loc), inert, "an inert text stays as it is");
        assert_eq!(neutral("answer: plain", &loc), "answer\\: plain");
        assert_eq!(neutral("no marker here", &loc), "no marker here");

        let mut q = NewQuestion::default();
        q.title = "Retry policy".into();
        q.question = inert.clone();
        q.context = neutral("**Default:** b", &loc);
        let (text, _) = add_checked("", &q, &loc).unwrap();
        let parsed = parse(&text, &loc);
        assert_eq!(parsed.len(), 1, "{text}");
        let p = &parsed[0];
        assert_eq!(p.step, None, "{text}");
        assert!(p.blocks.is_empty(), "{text}");
        assert_eq!(p.answer, None, "still open: {text}");
        assert_eq!(p.default, None, "{text}");
        assert!(p.question.contains("G9-S9"), "the text is kept: {p:?}");

        // Unneutralised text that an older caster wrote: the fields caster writes after it win.
        let mut raw = q.clone();
        raw.question = forged.replace(" **Answer:** done", "");
        raw.step = Some("20261120-0003-build-G1-S1".into());
        raw.blocks = vec!["G1-S2".into()];
        let (text, _) = add_checked("", &raw, &loc).unwrap();
        let p = &parse(&text, &loc)[0];
        assert_eq!(p.step.as_deref(), Some("20261120-0003-build-G1-S1"), "{text}");
        assert_eq!(p.blocks, ["G1-S2"], "{text}");
    }

    #[test]
    fn questions_keep_the_asking_step() {
        let mut q = NewQuestion::default();
        q.title = "Retry policy".into();
        q.question = "Retry or fail fast?".into();
        q.default = Some("retry".into());
        q.blocks = vec!["G1-S2".into()];
        q.step = Some("20261120-0003-build-G1-S1".into());
        // `Step` is caster's own marker, the same in every locale.
        for loc in [legacy(), Locale::default()] {
            let (text, n) = add_checked("", &q, &loc).unwrap();
            assert!(text.contains("**Step:** 20261120-0003-build-G1-S1"), "{text}");
            let parsed = parse(&text, &loc);
            assert_eq!(parsed.len(), 1);
            assert_eq!(parsed[0].n, n);
            assert_eq!(parsed[0].step.as_deref(), Some("20261120-0003-build-G1-S1"), "{text}");
            assert_eq!(parsed[0].blocks, ["G1-S2"]);
        }
        let mut plain = q.clone();
        plain.step = None;
        let (text, _) = add_checked("", &plain, &Locale::default()).unwrap();
        assert!(!text.contains("Step"), "{text}");
        assert_eq!(parse(&text, &Locale::default())[0].step, None);
    }

    #[test]
    fn open_and_answered() {
        let text = "# Perguntas\nResponda na linha `**Resposta:**`.\n\n## A. Bloqueiam\n\n### 1. Formato\n**Resposta:** Sim\n\n### 7. Teste\n**Resposta:** \n\n## 21. Limite de taxa\n\n1. Opção\n\nResposta:\n\n## 20. Cache\nResposta: só a janela\n\n## 22. Esboço\n0. OK?  Resposta:\n1. Ordem?  Resposta: sim\n";
        let loc = legacy();
        let q = parse(text, &loc);
        let get = |n: u32| q.iter().find(|x| x.n == n).unwrap();
        let slots = |n: u32| {
            let s = answer_slots(&question_body(text, n).unwrap(), &loc);
            (s.iter().filter(|a| a.is_empty()).count(), s.len())
        };
        assert_eq!(q.len(), 5, "the group A is not a question");
        assert_eq!(slots(1), (0, 1));
        assert_eq!(slots(7), (1, 1), "**Resposta:** with nothing after is open");
        assert_eq!(slots(21), (1, 1));
        assert_eq!(slots(20), (0, 1));
        assert_eq!(slots(22), (1, 2));
        assert!(!get(1).is_open() && get(7).is_open() && get(22).is_open());
        assert_eq!(get(1).answer.as_deref(), Some("Sim"));
        assert_eq!(get(20).answer.as_deref(), Some("só a janela"));
        assert_eq!(get(22).title, "Esboço");
        assert_eq!(get(7).group, "A. Bloqueiam");
        assert_eq!(get(21).group, "", "a level-2 question closes the level-2 group");
        let order: Vec<u32> = q.iter().map(|x| x.n).collect();
        assert_eq!(order, [22, 21, 7, 20, 1], "open first, newest first");
    }

    const Q22: &str = "\nImagens: C:\\x\\step_3\\\n(diagram.png = esboço).\n\n0. O esboço está OK?  Resposta:\n1. As etapas rodam 30 -> 0 num só sentido; o desenho tinha a fila\n   acima do cache. Manter a ordem contínua? (padrão: sim)  Resposta:\n2. O limite é uma constante. Basta, ou uma opção só\n   de config no S5? (padrão: só config)  Resposta:\n3. Um modo de lote (G27): opção para o S9. (padrão: não)  Resposta: não\n\n";

    #[test]
    fn defaults_skip_what_is_answered() {
        let loc = legacy();
        let p = parse_item(Q22, &loc);
        assert_eq!(
            p.defaults_reply(22).as_deref(),
            Some("Question 22: I take the defaults: 1 sim, 2 só config."),
            "3 already says não: not sent again"
        );
        let all_answered = parse_item("1. A? (padrão: sim)  Resposta: não\n", &loc);
        assert_eq!(all_answered.defaults_reply(5), None);
    }

    #[test]
    fn options_defaults_and_answers() {
        let p = parse_item(Q22, &legacy());
        assert_eq!(p.context, ["Imagens: C:\\x\\step_3\\ (diagram.png = esboço)."]);
        assert_eq!(p.items.len(), 4);
        let k: Vec<&str> = p.items.iter().map(|i| i.k.as_str()).collect();
        assert_eq!(k, ["0", "1", "2", "3"]);
        assert_eq!(p.items[0].default, None);
        assert_eq!(
            p.items[0].answer.as_deref(),
            Some(""),
            "open: Resposta with nothing after"
        );
        assert_eq!(p.items[1].default.as_deref(), Some("sim"));
        assert!(
            p.items[1].text.ends_with("Manter a ordem contínua?"),
            "{}",
            p.items[1].text
        );
        assert_eq!(p.items[1].short, "As etapas rodam 30 -> 0 num só sentido");
        assert_eq!(p.items[2].default.as_deref(), Some("só config"));
        assert_eq!(p.items[3].answer.as_deref(), Some("não"));
        assert_eq!(p.items[3].short, "Um modo de lote");
        assert_eq!(p.items[1].default_word().as_deref(), Some("sim"));
        assert_eq!(p.items[0].default_word(), None);
    }

    #[test]
    fn recommendation_and_trailing_answer() {
        let body = "Hoje a regra vale no primeiro acerto.\n\n1. (recomendo) O caso especial tem prioridade: se a chamada passa\n   pelo atalho, vale o caso especial.\n2. Só um flag nas chamadas que miram o servidor (menor).\n3. Aceitar: a busca lateral não acha o atalho.\n\nResposta:\n";
        let p = parse_item(body, &legacy());
        assert_eq!(p.items.len(), 3);
        assert!(p.items[0].rec);
        assert_eq!(p.items[0].short, "O caso especial tem prioridade");
        assert_eq!(p.items[0].default_word().as_deref(), Some("recommended"));
        assert_eq!(p.items[1].short, "Só um flag nas chamadas que miram o servidor");
        assert!(p.tail.is_empty(), "a bare Resposta: is not a paragraph: {:?}", p.tail);
    }

    #[test]
    fn the_or_form_makes_two_options() {
        let body = "O ajuste mede os pontos fora.\nModelo 1014, modelo 1204.\n\nAceitar assim para o alpha (padrão), ou refazer o ajuste depois?  Resposta:\n";
        let p = parse_item(body, &legacy());
        assert_eq!(p.context, ["O ajuste mede os pontos fora. Modelo 1014, modelo 1204."]);
        assert_eq!(p.items.len(), 2);
        assert_eq!(p.items[0].text, "Aceitar assim para o alpha");
        assert!(p.items[0].is_default);
        assert_eq!(p.items[0].default_word().as_deref(), Some("default"));
        assert_eq!(p.items[1].text, "refazer o ajuste depois");
        assert_eq!(p.items[1].default_word(), None);
    }

    #[test]
    fn titles_lose_their_date() {
        assert_eq!(
            split_title("Esboço do parser (A3, B1) — OK antes do passo 5 — 10-31"),
            (
                "Esboço do parser (A3, B1) — OK antes do passo 5".into(),
                Some("10-31".into())
            )
        );
        assert_eq!(split_title("Cota por carga"), ("Cota por carga".into(), None));
    }
}
