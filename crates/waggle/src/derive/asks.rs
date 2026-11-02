//! What the orchestrator asks of the owner, read from its job and its words:
//! - the job's `needs` split into parts ("reply go to resume; answer questions 21, 22, 23; provide W2 palette and
//!   durable folder"): go, questions, and sign-offs;
//! - the "on go" list: the newest message that says what happens "when you say go", and its numbered items;
//! - for each open question: when the conversation first named it, its newest "- 22: ..." line, the "until you answer
//!   question 21" sentence, and from those a one-line "unblocks" phrase.

use super::Said;
use chrono::{DateTime, Utc};
use regex::Regex;
use std::collections::HashMap;
use std::sync::LazyLock;

/// One part of the job's `needs`.
#[derive(Debug, Clone, PartialEq)]
pub enum Need {
    /// "reply go to resume".
    Go,
    /// "answer questions 21, 22, 23".
    Questions(Vec<u32>),
    /// "push the foundation".
    Push,
    /// Something to provide or sign off ("W2 palette", "durable folder").
    SignOff(String),
}

static GO_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(?:reply|say|send)\s+go\b").unwrap());
static QUESTIONS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bquestions?\s+(\d+(?:(?:\s*,\s*|\s+and\s+|\s*,\s*and\s+|-)\d+)*)").unwrap());
static VERB: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:please\s+)?(?:provide|give|approve|confirm|decide(?:\s+on)?|sign\s+off(?:\s+on)?|send|review|ok|your\s+ok\s+(?:on|for))\s+(?:the\s+|your\s+)?")
        .unwrap()
});
static SPLIT_AND: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*,\s*(?:and\s+)?|\s+and\s+").unwrap());

/// The job's `needs` in parts.
pub fn split_needs(needs: &str) -> Vec<Need> {
    let mut out = Vec::new();
    for part in needs.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        if GO_WORD.is_match(part) {
            out.push(Need::Go);
        } else if let Some(m) = QUESTIONS.captures(part) {
            let nums: Vec<u32> = expand_numbers(&m[1]);
            out.push(Need::Questions(nums));
        } else if part.to_lowercase().starts_with("push") {
            out.push(Need::Push);
        } else {
            let rest = VERB.replace(part, "");
            for item in SPLIT_AND.split(&rest).map(str::trim).filter(|s| !s.is_empty()) {
                let item = item.strip_prefix("the ").unwrap_or(item);
                out.push(Need::SignOff(item.trim_end_matches('.').to_string()));
            }
        }
    }
    out
}

/// "21, 22 and 23" -> [21, 22, 23]; "21-23" -> [21, 22, 23].
fn expand_numbers(s: &str) -> Vec<u32> {
    let mut out = Vec::new();
    for part in s.split([',', ' ']).filter(|p| !p.is_empty() && *p != "and") {
        if let Some((a, b)) = part.split_once('-') {
            if let (Ok(a), Ok(b)) = (a.parse::<u32>(), b.parse::<u32>())
                && b >= a
                && b - a < 50
            {
                out.extend(a..=b);
            }
        } else if let Ok(n) = part.parse() {
            out.push(n);
        }
    }
    out
}

/// The "on go" list.
#[derive(Debug, Clone, Default)]
pub struct Queue {
    pub items: Vec<(u32, String)>,
    /// The file it is kept in ("queue_10-28.md"), if the message names one.
    pub file: Option<String>,
    /// The message that lists it.
    pub said: Option<Said>,
}

static QFILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"in (\S+\.md)").unwrap());
static QITEM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(\d+)\.\s+(.*?)[;.]?$").unwrap());

/// The newest message that says what happens "when you say go", and the numbered list after that phrase.
pub fn queue(said: &[Said]) -> Queue {
    let Some(msg) = said.iter().rev().find(|x| x.text.contains("when you say go")) else {
        return Queue::default();
    };
    let after = msg.text.split_once("when you say go").map_or("", |(_, a)| a);
    let mut lines = after.split('\n');
    let first = lines.next().unwrap_or("");
    let file = QFILE
        .captures(first)
        .map(|m| m[1].trim_end_matches([':', '.', ',']).to_string());
    let mut items = Vec::new();
    for ln in lines {
        if let Some(m) = QITEM.captures(ln) {
            items.push((m[1].parse().unwrap_or(0), m[2].to_string()));
        } else if !items.is_empty() && ln.trim().is_empty() {
            break;
        }
    }
    Queue {
        items,
        file,
        said: Some(msg.clone()),
    }
}

/// The owner's words that paused the work: their newest message at or before the job's last update.
pub fn paused(yours: &[Said], job_updated: Option<DateTime<Utc>>) -> Option<Said> {
    yours
        .iter()
        .rev()
        .find(|x| !x.text.starts_with("This session") && (job_updated.is_none() || x.when <= job_updated))
        .cloned()
}

static MENTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*-\s*(\d+)(?:\s*\(new\))?:\s*(.+)$").unwrap());
static HOLD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([^.\n]*until you answer question (\d+)[^.\n]*\.)").unwrap());
static NEW_BULLET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*-\s*(\d+)\s*\(new\):").unwrap());

/// What the conversation says of the open questions.
#[derive(Debug, Default, Clone)]
pub struct QuestionTalk {
    /// The newest "- 22: ..." line for each.
    pub mention: HashMap<u32, Said>,
    /// The newest "... until you answer question 21." sentence for each.
    pub hold: HashMap<u32, Said>,
    /// When the conversation first named it ("question 21", "questions 21 and 22", "- 23 (new): ...").
    pub asked: HashMap<u32, DateTime<Utc>>,
}

pub fn question_talk(said: &[Said], open: &[u32]) -> QuestionTalk {
    let mut t = QuestionTalk::default();
    for x in said.iter().rev() {
        for ln in x.text.lines() {
            if let Some(m) = MENTION.captures(ln) {
                let n: u32 = m[1].parse().unwrap_or(0);
                if open.contains(&n) && !t.mention.contains_key(&n) {
                    t.mention.insert(
                        n,
                        Said {
                            text: m[2].trim().to_string(),
                            when: x.when,
                        },
                    );
                }
            }
        }
        for m in HOLD.captures_iter(&x.text) {
            let n: u32 = m[2].parse().unwrap_or(0);
            t.hold.entry(n).or_insert_with(|| Said {
                text: m[1].trim().to_string(),
                when: x.when,
            });
        }
    }
    for x in said {
        let Some(when) = x.when else { continue };
        let mut named: Vec<u32> = QUESTIONS
            .captures_iter(&x.text)
            .flat_map(|m| expand_numbers(&m[1]))
            .collect();
        named.extend(
            NEW_BULLET
                .captures_iter(&x.text)
                .filter_map(|m| m[1].parse::<u32>().ok()),
        );
        for n in named {
            if open.contains(&n) {
                t.asked.entry(n).or_insert(when);
            }
        }
    }
    t
}

static ON_HOLD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b([A-Z]\d+[A-Z]?) stays on hold").unwrap());
static LANE_WAITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"The (\w+) lane waits").unwrap());
static DEFAULT_SAID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(default: ([^)]+)\)").unwrap());

/// What answering a question unblocks, in a few words: "S3E is on hold", "the W5 lane waits", "default: yes".
pub fn why_of(hold: Option<&Said>, mention: Option<&Said>) -> String {
    if let Some(m) = hold.and_then(|h| ON_HOLD.captures(&h.text)) {
        return format!("{} is on hold", &m[1]);
    }
    if let Some(mm) = mention {
        if let Some(m) = LANE_WAITS.captures(&mm.text) {
            return format!("the {} lane waits", &m[1]);
        }
        if let Some(m) = DEFAULT_SAID.captures(&mm.text) {
            return format!("default: {}", &m[1]);
        }
    }
    String::new()
}

/// The order of the asks by what each unblocks: a waiting lane first, then a hold, then a default, then the rest.
pub fn rank_of(why: &str) -> u32 {
    if why.contains("waits") {
        10
    } else if why.contains("hold") {
        20
    } else if why.contains("default") {
        30
    } else {
        35
    }
}

static STOP: &[&str] = &["the", "a", "an", "of", "on", "for", "and", "your", "to", "in"];

/// What the conversation said of a sign-off ("W2 palette"): the newest sentence naming its words (a whole sentence of
/// 40 characters or more when one exists), and when it was first named.
pub fn signoff_talk(item: &str, said: &[Said], ids: &super::work::Ids) -> (Option<Said>, Option<DateTime<Utc>>) {
    let words: Vec<String> = item
        .split_whitespace()
        .filter(|w| !STOP.contains(&w.to_lowercase().as_str()) && ids.refs(w, true).is_empty())
        .map(|w| w.to_lowercase())
        .collect();
    if words.is_empty() {
        return (None, None);
    }
    let hits = |text: &str| {
        let l = text.to_lowercase();
        words.iter().all(|w| l.contains(w.as_str()))
    };
    let first = said.iter().find(|x| hits(&x.text)).and_then(|x| x.when);
    let mut short: Option<Said> = None;
    for x in said.iter().rev() {
        for ln in x.text.lines().rev() {
            for sent in sentences(ln).into_iter().rev() {
                if !hits(&sent) {
                    continue;
                }
                let s = Said {
                    text: sent.trim().trim_start_matches("- ").trim().to_string(),
                    when: x.when,
                };
                if s.text.chars().count() >= 40 {
                    return (Some(s), first);
                }
                short.get_or_insert(s);
            }
        }
    }
    (short, first)
}

/// A line cut into sentences at ". " (a colon keeps its sentence whole).
fn sentences(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = line.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        cur.push(*c);
        if matches!(c, '.' | '?' | '!') && chars.get(i + 1).is_none_or(|n| *n == ' ') {
            out.push(std::mem::take(&mut cur).trim().to_string());
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

static KIMI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([\d.]+)% of the 5 h window,? (?:and )?([\d.]+)% of the month").unwrap());

/// Kimi's last quota as the orchestrator reported it ("Kimi quota: 23.5% of the 5 h window, 19.1% of the month").
#[derive(Debug, Clone, PartialEq)]
pub struct KimiSaid {
    pub five: String,
    pub month: String,
    pub when: Option<DateTime<Utc>>,
}

pub fn kimi_said(said: &[Said]) -> Option<KimiSaid> {
    for x in said.iter().rev() {
        for ln in x.text.lines() {
            if ln.contains("Kimi quota")
                && let Some(m) = KIMI.captures(ln)
            {
                return Some(KimiSaid {
                    five: m[1].to_string(),
                    month: m[2].to_string(),
                    when: x.when,
                });
            }
        }
    }
    None
}

static HALF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b([A-Z]\d+[A-Z]?) merge (?:left )?half[- ]done|holds the ([A-Z]\d+[A-Z]?) merge halfway").unwrap()
});

/// The slice whose merge was left half done ("with the E6B merge left half-done"), from the recap or the newest
/// message that says so.
pub fn half_merge(recap: &str, said: &[Said]) -> Option<String> {
    std::iter::once(recap)
        .chain(said.iter().rev().map(|x| x.text.as_str()))
        .find_map(|t| {
            HALF.captures(t)
                .and_then(|m| m.get(1).or(m.get(2)).map(|g| g.as_str().to_string()))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(h: u32, m: u32) -> Option<DateTime<Utc>> {
        Some(Utc.with_ymd_and_hms(2026, 10, 31, h, m, 0).unwrap())
    }
    fn said(h: u32, m: u32, t: &str) -> Said {
        Said {
            text: t.into(),
            when: at(h, m),
        }
    }

    #[test]
    fn needs_split_into_go_questions_and_signoffs() {
        let n = split_needs("reply go to resume; answer questions 21, 22, 23; provide W2 palette and durable folder");
        assert_eq!(
            n,
            [
                Need::Go,
                Need::Questions(vec![21, 22, 23]),
                Need::SignOff("W2 palette".into()),
                Need::SignOff("durable folder".into())
            ]
        );
        assert_eq!(
            split_needs("answer questions 21-23; push the foundation; sign off the W3 plan, the kit and the palette"),
            [
                Need::Questions(vec![21, 22, 23]),
                Need::Push,
                Need::SignOff("W3 plan".into()),
                Need::SignOff("kit".into()),
                Need::SignOff("palette".into())
            ]
        );
        assert!(split_needs("").is_empty());
    }

    #[test]
    fn the_on_go_list() {
        let s = vec![
            said(10, 0, "Old: when you say go\n1. nothing"),
            said(
                11,
                0,
                "The foundation is dirty.\n\nThe queue for when you say go is in queue_10-28.md:\n1. finish the E6B, E3C and K2 merges;\n2. merge S2;\n3. write the W5 brief.\n\nStill waiting on you:\n1. not this",
            ),
        ];
        let q = queue(&s);
        assert_eq!(q.file.as_deref(), Some("queue_10-28.md"));
        assert_eq!(
            q.items,
            [
                (1, "finish the E6B, E3C and K2 merges".to_string()),
                (2, "merge S2".to_string()),
                (3, "write the W5 brief".to_string())
            ]
        );
        assert_eq!(q.said.unwrap().when, at(11, 0));
        assert!(queue(&[said(1, 0, "nothing here")]).items.is_empty());
    }

    #[test]
    fn paused_is_the_owners_last_word_before_the_block() {
        let yours = vec![
            said(9, 0, "go"),
            said(14, 26, "hoje não é para puxar trabalho"),
            said(15, 0, "later"),
        ];
        assert_eq!(
            paused(&yours, at(14, 27)).unwrap().text,
            "hoje não é para puxar trabalho"
        );
        let compacted = vec![
            said(9, 0, "go"),
            said(9, 5, "This session is being continued from a summary"),
        ];
        assert_eq!(paused(&compacted, at(10, 0)).unwrap().text, "go");
    }

    #[test]
    fn question_talk_and_why() {
        let s = vec![
            said(
                15,
                13,
                "Decision needed (question 21, also in the questions file): how should a swing pick?",
            ),
            said(15, 18, "S3E stays on hold until you answer question 21. More."),
            said(
                15,
                59,
                "I've added the sign-off as question 22 in your questions file.\n- 0: Is the plan OK?",
            ),
            said(
                19,
                18,
                "Waiting on you:\n- 21: how melee picks the weak spot.\n- 22: your OK on the Sump plan. The W5 lane waits for this.\n- 23 (new): whether to accept the fit (default: accept for the alpha).",
            ),
        ];
        let t = question_talk(&s, &[21, 22, 23, 9]);
        assert_eq!(t.asked[&21], at(15, 13).unwrap());
        assert_eq!(t.asked[&22], at(15, 59).unwrap());
        assert_eq!(t.asked[&23], at(19, 18).unwrap());
        assert!(!t.asked.contains_key(&9), "never named: an older question");
        assert_eq!(
            t.mention[&22].text,
            "your OK on the Sump plan. The W5 lane waits for this."
        );
        assert_eq!(t.hold[&21].text, "S3E stays on hold until you answer question 21.");
        assert_eq!(why_of(t.hold.get(&21), t.mention.get(&21)), "S3E is on hold");
        assert_eq!(why_of(t.hold.get(&22), t.mention.get(&22)), "the W5 lane waits");
        assert_eq!(why_of(None, t.mention.get(&23)), "default: accept for the alpha");
        assert_eq!(why_of(None, None), "");
        let mut r = ["default: x", "", "S3E is on hold", "the W5 lane waits"].map(|w| (rank_of(w), w));
        r.sort();
        assert_eq!(
            r.map(|x| x.1),
            ["the W5 lane waits", "S3E is on hold", "default: x", ""]
        );
    }

    #[test]
    fn signoffs_find_a_whole_sentence() {
        let ids = super::super::work::Ids::new(["G30-W2"]);
        let s = vec![
            said(
                14,
                53,
                "- Next: the W2 merge. Your palette sign-off for W2 is still open.",
            ),
            said(18, 0, "Still waiting on you:\n- the W2 palette;\n- the durable folder."),
            said(
                18,
                5,
                "One proposal in the doc needs your OK: move the reviews into a durable folder outside the repo.",
            ),
        ];
        let (line, first) = signoff_talk("W2 palette", &s, &ids);
        assert_eq!(line.unwrap().text, "Your palette sign-off for W2 is still open.");
        assert_eq!(first, at(14, 53));
        let (line, _) = signoff_talk("durable folder", &s, &ids);
        assert!(line.unwrap().text.starts_with("One proposal in the doc needs your OK"));
        assert_eq!(signoff_talk("unheard of thing", &s, &ids).0, None);
    }

    #[test]
    fn kimi_and_half_merge() {
        let s = vec![
            said(
                15,
                10,
                "Kimi quota after the run: 23.5% of the 5 h window and 19.1% of the month. Then more.",
            ),
            said(16, 0, "The foundation holds the E6B merge halfway: staged."),
        ];
        let k = kimi_said(&s).unwrap();
        assert_eq!((k.five.as_str(), k.month.as_str()), ("23.5", "19.1"));
        assert_eq!(half_merge("", &s).as_deref(), Some("E6B"));
        assert_eq!(
            half_merge("work is paused, with the E6B merge left half-done but kept", &[]).as_deref(),
            Some("E6B")
        );
        assert_eq!(half_merge("all clean", &[]), None);
    }
}
