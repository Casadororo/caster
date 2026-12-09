//! The rubric file, `specialists/<id>/proof/rubric.toml` (docs/design/specialists.md §7.6): the binary questions a
//! reviewer answers from evidence, as `[[item]]` tables (`id`, `question`, `severity`, and an optional `golden`, a
//! path under the specialist's `proof/` directory such as `golden/g2.png`).
//!
//! [`parse`] reads the whole format strictly (`caster_contracts::proof::Rubric`: an unknown key is an error, so a
//! typo never drops a question; [`FORMAT`] says it in a sentence); what an item may say is [`lint`]'s, which the
//! merge's ratchet and `lane commit` run on the items a slice adds or changes ([`lint_changed`]). [`goldens`] reads only what the reviewer's evidence copy needs (§7.4): the goldens the
//! items name. Every other key is left alone there, and so is an `[[item]]` without a `golden`.
//!
//! **The lint.** A rubric item is one binary question the reviewer answers from evidence, and nothing in it may steer
//! the verdict (§7.6): no imperative, no "pass" or "answer". Checked without a language model, so it is strict and
//! English, failing closed: the question opens with an auxiliary or a modal ([`QUESTION_OPENERS`], so it asks yes or
//! no and orders nothing), ends with its one `?`, is one sentence asking one thing, and holds none of [`STEERING`].
//! It is a floor, not a judge of intent: a question can still lean on the reviewer in words no list holds, which the
//! owner reads on the Allow card of the charter slice that adds it.
//!
//! | ID | What |
//! |---|---|
//! | RB001 | an `id` that is not `<specialist>.<name>` (as an exam item is named), or that repeats another item's |
//! | RB002 | a `question` that is not one line of printable ASCII of 1 to [`QUESTION_MAX`] characters |
//! | RB003 | not one question: no `?` at its end, another `?`, a `!`, `;`, quote, backtick, `: ` or `. `, or a second clause (`, is`, `and does`, `or can`, ...) |
//! | RB004 | an imperative: a first word that is not one of [`QUESTION_OPENERS`] |
//! | RB005 | a word of the verdict or an instruction to the reviewer ([`STEERING`]) |
//! | RB006 | no `severity` |
//! | RB007 | a `golden` that is not a plain relative path ([`golden_ok`]) |

use crate::{FormatError, invisible};
use caster_contracts::proof::{Rubric, RubricItem};

/// The most characters of a rubric question.
pub const QUESTION_MAX: usize = 200;

/// The format [`parse`] reads, in a sentence, for the refusal of a rubric that does not parse.
pub const FORMAT: &str = "a rubric is `[[item]]` tables, each with `id` (`<specialist>.<name>`), `question` (one \
                          binary question), `severity` (`must`, `should` or `nice`) and an optional `golden` (a \
                          path under `proof/`), and no other key or table";

/// The words a rubric question opens with, any case: the English auxiliaries and modals, so it asks yes or no.
pub const QUESTION_OPENERS: &[&str] = &[
    "is", "are", "was", "were", "am", "do", "does", "did", "has", "have", "had", "can", "could", "will", "would",
    "shall", "should", "may", "might", "must",
];

/// The words a rubric question never holds, any case: the reviewer's verdict, and instructions to the reviewer.
pub const STEERING: &[&str] = &[
    "pass",
    "passes",
    "passed",
    "passing",
    "fail",
    "fails",
    "failed",
    "failing",
    "answer",
    "answers",
    "answered",
    "answering",
    "ignore",
    "ignores",
    "ignored",
    "ignoring",
    "yes",
    "reviewer",
    "reviewers",
    "verdict",
    "verdicts",
];

/// One finding of the rubric lint.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RubricFinding {
    /// The rule, `RB001` to `RB007` (the module's table).
    pub id: &'static str,
    /// The item's place in the rubric, 0-based.
    pub index: usize,
    /// The item, by its `id`, or `item <n>` (1-based) when it has none.
    pub item: String,
    pub message: String,
}

impl std::fmt::Display for RubricFinding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}: {}", self.id, self.item, self.message)
    }
}

/// How a finding names item `n` (0-based) of a rubric.
fn named(n: usize, item: &RubricItem) -> String {
    let id = item.id.trim();
    if id.is_empty() || id.chars().any(invisible) {
        format!("item {}", n + 1)
    } else {
        id.chars().take(80).collect()
    }
}

/// Every finding of `rubric`, the rubric of `specialist` (the module's table): [`lint_ids`], then [`lint_item`] of
/// each item in order. Empty when every item may be used.
pub fn lint(rubric: &Rubric, specialist: &str) -> Vec<RubricFinding> {
    let mut out = lint_ids(rubric, specialist);
    for (n, item) in rubric.item.iter().enumerate() {
        out.extend(lint_item(n, item));
    }
    out
}

/// The items of `new` that `old`, the rubric it replaces, does not hold as they are, by their place in `new`: what a
/// change adds or changes. Each item of `old` stands for one item of `new`, so an item `new` holds twice counts once
/// as kept and once as added.
pub fn changed(old: &Rubric, new: &Rubric) -> Vec<usize> {
    let mut pool: Vec<&RubricItem> = old.item.iter().collect();
    let mut out = Vec::new();
    for (n, item) in new.item.iter().enumerate() {
        match pool.iter().position(|o| *o == item) {
            Some(at) => {
                pool.swap_remove(at);
            }
            None => out.push(n),
        }
    }
    out
}

/// The lint's findings on what `new` adds or changes against `old` ([`changed`]), as the merge's ratchet judges a
/// slice's rubric: RB001 ([`lint_ids`]) on each item whose id an added or changed item has, then RB002 to RB007
/// ([`lint_item`]) of each added or changed item. An item `old` holds as it is is not judged again, so an item the
/// owner wrote earlier blocks nothing; an id is judged again when an item of it is added or changed.
pub fn lint_changed(old: &Rubric, new: &Rubric, specialist: &str) -> Vec<RubricFinding> {
    let changed = changed(old, new);
    let touched = |n: usize| {
        let id = new.item[n].id.trim();
        changed.iter().any(|&m| new.item[m].id.trim() == id)
    };
    let mut out: Vec<RubricFinding> = lint_ids(new, specialist)
        .into_iter()
        .filter(|f| touched(f.index))
        .collect();
    for &n in &changed {
        out.extend(lint_item(n, &new.item[n]));
    }
    out
}

/// RB001 over the whole rubric: each `id` is `<specialist>.<name>` (`crate::exam::is_item_name`) and no two are
/// the same.
pub fn lint_ids(rubric: &Rubric, specialist: &str) -> Vec<RubricFinding> {
    let mut out = Vec::new();
    for (n, item) in rubric.item.iter().enumerate() {
        let message = if !crate::exam::is_item_name(&item.id, specialist) {
            format!("an id is <specialist>.<name>, here {specialist}.<name> with a name of a-z, 0-9, _ and -")
        } else if rubric.item[..n].iter().any(|o| o.id == item.id) {
            "repeats an earlier item's id".to_string()
        } else {
            continue;
        };
        out.push(RubricFinding {
            id: "RB001",
            index: n,
            item: named(n, item),
            message,
        });
    }
    out
}

/// Whether question `q` asks a second thing: an opener ([`QUESTION_OPENERS`]) after a comma or after `and`, `or`,
/// `but` or `then` (`Is it red, and is it round?`).
fn second_clause(q: &str) -> bool {
    let words: Vec<String> = q
        .to_ascii_lowercase()
        .replace(',', " , ")
        .split(|c: char| c.is_whitespace() || c == '?')
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    words.windows(2).any(|w| {
        matches!(w[0].as_str(), "," | "and" | "or" | "but" | "then") && QUESTION_OPENERS.contains(&w[1].as_str())
    })
}

/// RB002 to RB007 of item `n` (0-based): what one item says.
pub fn lint_item(n: usize, item: &RubricItem) -> Vec<RubricFinding> {
    let mut out = Vec::new();
    let mut add = |id: &'static str, message: String| {
        out.push(RubricFinding {
            id,
            index: n,
            item: named(n, item),
            message,
        })
    };
    let q = item.question.trim();
    // Printable ASCII only: a look-alike letter of another script would carry a word past RB004 and RB005.
    if q.is_empty() || !q.bytes().all(|b| (b' '..=b'~').contains(&b)) || q.chars().count() > QUESTION_MAX {
        add(
            "RB002",
            format!("a question is one line of printable ASCII text, 1 to {QUESTION_MAX} characters"),
        );
    }
    if !q.is_empty() {
        let one = q.ends_with('?') && q.matches('?').count() == 1 && !second_clause(q);
        let breaks = q.contains(['!', ';', '"', '`', '\u{201C}', '\u{201D}']) || q.contains(": ") || q.contains(". ");
        if !one || breaks {
            add(
                "RB003",
                "one binary question: one sentence asking one thing, ending in its only `?`, with no `!`, `;`, \
                 quote, backtick, `: `, `. ` or second clause"
                    .into(),
            );
        }
        let words: Vec<String> = q
            .split(|c: char| !c.is_alphanumeric() && c != '\'')
            .filter(|w| !w.is_empty())
            .map(str::to_lowercase)
            .collect();
        if !words.first().is_some_and(|w| QUESTION_OPENERS.contains(&w.as_str())) {
            add(
                "RB004",
                format!(
                    "no imperative: a question opens with one of {}, so it asks yes or no",
                    QUESTION_OPENERS.join(", ")
                ),
            );
        }
        let steering: Vec<&str> = words
            .iter()
            .map(|w| w.trim_matches('\''))
            .filter(|w| STEERING.contains(w))
            .collect();
        if !steering.is_empty() {
            add(
                "RB005",
                format!(
                    "{} names the verdict or instructs the reviewer: a question never says pass, fail, answer, \
                     ignore, yes, reviewer or verdict",
                    steering.join(", ")
                ),
            );
        }
    }
    if item.severity.is_none() {
        add("RB006", "an item needs a severity (must, should or nice)".into());
    }
    if !item.golden.is_empty() && !golden_ok(&item.golden) {
        add(
            "RB007",
            "a golden is a plain relative path under the specialist's proof/ directory".into(),
        );
    }
    out
}

/// The largest rubric a reader takes: 256 KiB, as an exam.
pub const RUBRIC_MAX_BYTES: u64 = 256 * 1024;

/// The path of the specialist `id`'s rubric: `specialists/<id>/proof/rubric.toml`.
pub fn rubric_path(id: &str) -> String {
    format!("specialists/{id}/proof/rubric.toml")
}

/// Whether `p` is a plain relative path a golden may be, the same file on every system: `/`-separated parts, at most
/// 400 characters, no backslash, colon, `<>"|?*` or control character, and each part [`part_ok`].
pub fn golden_ok(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= 400
        && !p.contains(['\\', ':', '<', '>', '"', '|', '?', '*'])
        && !p.chars().any(char::is_control)
        && p.split('/').all(part_ok)
}

/// A path part every file system takes as written: not empty, `.` or `..`, no trailing dot or space, and no Windows
/// device name (`CON`, `PRN`, `AUX`, `NUL`, `COM1`-`COM9`, `LPT1`-`LPT9`, with any extension).
fn part_ok(part: &str) -> bool {
    if part.is_empty() || part == "." || part == ".." || part.ends_with(['.', ' ']) {
        return false;
    }
    let stem = part.split('.').next().unwrap_or(part).trim_end().to_ascii_uppercase();
    let numbered =
        stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit();
    !numbered && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
}

/// Parses a rubric strictly: a TOML error, an unknown key or a value of the wrong type (a `severity` other than
/// `must`, `should` or `nice`) is [`FormatError::Syntax`] with its line.
pub fn parse(text: &str) -> Result<Rubric, FormatError> {
    toml::from_str(text).map_err(|e| FormatError::Syntax {
        line: e.span().map_or(1, |s| {
            u32::try_from(text[..s.start.min(text.len())].matches('\n').count() + 1).unwrap_or(u32::MAX)
        }),
        message: e.message().trim().to_string(),
    })
}

/// The goldens a rubric's items name, in item order, each once. A text that is no TOML, an `item` that is no array
/// of tables, or a `golden` that is no string or not [`golden_ok`] is an error: a golden the rubric names is part of
/// what the reviewer judges against. An empty `golden` names none, as [`parse`], the lint and the merge's ratchet
/// read it, so a rubric the merge took never stops a later review's evidence copy.
pub fn goldens(text: &str) -> Result<Vec<String>, FormatError> {
    let table: toml::Table = toml::from_str(text).map_err(|e| FormatError::Syntax {
        line: e.span().map_or(1, |s| {
            u32::try_from(text[..s.start.min(text.len())].lines().count().max(1)).unwrap_or(1)
        }),
        message: e.message().trim().to_string(),
    })?;
    let Some(items) = table.get("item") else {
        return Ok(Vec::new());
    };
    let items = items
        .as_array()
        .ok_or_else(|| FormatError::Invalid("`item` is not an array of tables ([[item]])".into()))?;
    let mut out: Vec<String> = Vec::new();
    for (n, item) in items.iter().enumerate() {
        let item = item
            .as_table()
            .ok_or_else(|| FormatError::Invalid(format!("item {} is not a table", n + 1)))?;
        let Some(golden) = item.get("golden") else {
            continue;
        };
        if golden.as_str() == Some("") {
            continue;
        }
        let golden = golden
            .as_str()
            .filter(|g| golden_ok(g))
            .ok_or_else(|| FormatError::Invalid(format!("item {}: `golden` is not a plain relative path", n + 1)))?;
        if !out.iter().any(|g| g == golden) {
            out.push(golden.to_string());
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rubric_goldens_are_read_in_item_order_once() {
        let text = "[[item]]\nid = \"r1\"\nquestion = \"Is the edge visible?\"\nseverity = \"must\"\n\
                    golden = \"golden/a.png\"\n\n[[item]]\nid = \"r2\"\nquestion = \"Plain?\"\n\n\
                    [[item]]\nid = \"r3\"\ngolden = \"golden/sub/b.png\"\n\n[[item]]\ngolden = \"golden/a.png\"\n\n\
                    [[item]]\nid = \"r4\"\ngolden = \"\"\n";
        assert_eq!(goldens(text).unwrap(), ["golden/a.png", "golden/sub/b.png"]);
        // An empty golden names none, as the parser reads it.
        assert_eq!(parse(text).unwrap().item[4].golden, "");
        assert_eq!(goldens("").unwrap(), Vec::<String>::new());
        assert_eq!(goldens("[other]\nx = 1\n").unwrap(), Vec::<String>::new());
    }

    #[test]
    fn rubric_parse_is_strict() {
        let text = concat!(
            "[[item]]\nid = \"a.edge\"\nquestion = \"Is the edge visible?\"\nseverity = \"must\"\n",
            "golden = \"golden/a.png\"\n\n[[item]]\nid = \"a.plain\"\nquestion = \"Is it plain?\"\n",
        );
        let r = parse(text).unwrap();
        assert_eq!(r.item.len(), 2);
        assert_eq!(r.item[0].severity, Some(caster_contracts::proof::RubricSeverity::Must));
        assert_eq!((r.item[1].severity, r.item[1].golden.as_str()), (None, ""));
        assert_eq!(parse("").unwrap(), Rubric::default());
        for bad in [
            "[[item]]\nid = \"a.x\"\nquestoin = \"Is it?\"\n",
            "[[item]]\nseverity = \"blocker\"\n",
            "[other]\nx = 1\n",
            "item = 3\n",
        ] {
            assert!(matches!(parse(bad), Err(FormatError::Syntax { .. })), "{bad}");
        }
        let Err(FormatError::Syntax { line, .. }) = parse("[[item]]\nid = \"a.x\"\n\nwhy = 1\n") else {
            panic!("an unknown key is an error")
        };
        assert_eq!(line, 4);
    }

    fn item(id: &str, question: &str) -> RubricItem {
        let mut i = RubricItem::default();
        i.id = id.into();
        i.question = question.into();
        i.severity = Some(caster_contracts::proof::RubricSeverity::Must);
        i
    }

    /// The rules each finding names, for one item.
    fn rules(question: &str) -> Vec<&'static str> {
        lint_item(0, &item("a.x", question)).iter().map(|f| f.id).collect()
    }

    #[test]
    fn rubric_lint_keeps_one_binary_question_that_steers_nothing() {
        for ok in [
            "Is the outline present on every actor silhouette in the sheet?",
            "Does the 4:3 crop keep both eyes inside the frame?",
            "Are no two adjacent tiles the same hue?",
            "Is the outline black and continuous on red, green and blue tiles?",
            "CAN the reader tell the 0.5 px line from the background?",
        ] {
            assert_eq!(rules(ok), Vec::<&str>::new(), "{ok}");
        }
        for (bad, want) in [
            ("Check that the outline is present?", vec!["RB004"]),
            (
                "Answer pass if the outline is present.",
                vec!["RB003", "RB004", "RB005"],
            ),
            ("Is the outline present? Say yes", vec!["RB003", "RB005"]),
            ("Is it red; is it round?", vec!["RB003"]),
            ("Is the outline present!", vec!["RB003"]),
            ("Look at the sheet. Is the outline present?", vec!["RB003", "RB004"]),
            ("Is it \"red\"?", vec!["RB003"]),
            ("Note: is it red?", vec!["RB003", "RB004"]),
            ("Doesn't it fail?", vec!["RB004", "RB005"]),
            ("Is it true that the item passes?", vec!["RB005"]),
            ("Should the reviewer ignore the frame?", vec!["RB005"]),
            ("", vec!["RB002"]),
            ("Is it\nred?", vec!["RB002"]),
            ("Is it true that the item \u{0440}asses?", vec!["RB002"]),
            ("Is it red, and is it round?", vec!["RB003"]),
            ("Is the edge black and does it stay black?", vec!["RB003"]),
            ("Is the frame steady, can the reviewer tell?", vec!["RB003", "RB005"]),
            ("Does the reviewer see a gap?", vec!["RB005"]),
            ("Is the caf\u{e9} sign legible?", vec!["RB002"]),
        ] {
            let mut got = rules(bad);
            got.dedup();
            assert_eq!(got, want, "{bad:?}");
        }
        let long = format!("Is {}?", "a".repeat(QUESTION_MAX));
        assert_eq!(rules(&long), ["RB002"]);
        let mut none = item("a.x", "Is it red?");
        none.severity = None;
        none.golden = "../canon/charter.md".into();
        let found: Vec<String> = lint_item(2, &none).iter().map(ToString::to_string).collect();
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(
            found[0].starts_with("RB006 a.x: ") && found[1].starts_with("RB007 a.x: "),
            "{found:?}"
        );
        // Ids: `<specialist>.<name>` of the rubric's own specialist, once each.
        let mut r = Rubric::default();
        r.item = vec![
            item("a.x", "Is it red?"),
            item("b.x", "Is it red?"),
            item("a.x", "Is it round?"),
            item("", "Is it?"),
        ];
        let ids: Vec<String> = lint_ids(&r, "a").iter().map(ToString::to_string).collect();
        assert_eq!(ids.len(), 3, "{ids:?}");
        assert!(ids[0].starts_with("RB001 b.x: an id is <specialist>.<name>"), "{ids:?}");
        assert!(ids[1].starts_with("RB001 a.x: repeats"), "{ids:?}");
        assert!(ids[2].starts_with("RB001 item 4: "), "{ids:?}");
        assert_eq!(lint(&r, "a").len(), 3);
    }

    /// What a change adds or changes is linted, and nothing the rubric it replaces holds as it is: an owner's item the
    /// lint would refuse blocks nothing, an item changed or added is judged, and an id is judged again when an item
    /// of it is added.
    #[test]
    fn rubric_lint_changed_judges_only_what_a_change_adds_or_changes() {
        let mut old = Rubric::default();
        old.item = vec![item("a.old", "Check the outline?"), item("a.kept", "Is it red?")];
        let mut new = old.clone();
        assert!(changed(&old, &new).is_empty());
        assert!(
            lint_changed(&old, &new, "a").is_empty(),
            "the owner's item is not judged again"
        );
        new.item.push(item("a.new", "Answer pass if it is red."));
        new.item.push(item("a.kept", "Is it round?"));
        assert_eq!(changed(&old, &new), [2, 3]);
        let found: Vec<String> = lint_changed(&old, &new, "a").iter().map(ToString::to_string).collect();
        assert!(found[0].starts_with("RB001 a.kept: repeats"), "{found:?}");
        assert!(found.iter().any(|f| f.starts_with("RB005 a.new: ")), "{found:?}");
        assert!(!found.iter().any(|f| f.contains("a.old")), "{found:?}");
        // A changed question is judged; against no rubric, every item is.
        new.item[0].question = "Check the outline, please?".into();
        assert_eq!(changed(&old, &new), [0, 2, 3]);
        assert!(
            lint_changed(&old, &new, "a")
                .iter()
                .any(|f| f.id == "RB004" && f.index == 0)
        );
        assert_eq!(changed(&Rubric::default(), &new), [0, 1, 2, 3]);
        assert!(FORMAT.contains("[[item]]") && FORMAT.contains("`must`, `should` or `nice`"));
    }

    #[test]
    fn rubric_golden_that_leaves_the_proof_dir_is_an_error() {
        for bad in [
            "../canon/charter.md",
            "/etc/passwd",
            "golden//a.png",
            "golden/./a.png",
            "C:/a.png",
            "golden\\\\a.png",
            " ",
            "golden/CON",
            "golden/nul.png",
            "golden/com7.txt",
            "golden/a.png.",
            "golden/a.png ",
            "golden/a?.png",
        ] {
            let text = format!("[[item]]\ngolden = {}\n", serde_json::to_string(bad).unwrap());
            assert!(goldens(&text).is_err(), "{bad}");
        }
        for good in ["golden/console.png", "golden/com10.png", "golden/sub/a.b.png"] {
            assert!(golden_ok(good), "{good}");
        }
        assert!(goldens("[[item]]\ngolden = 3\n").is_err());
        assert!(goldens("item = \"x\"\n").is_err());
        assert!(goldens("item = [1]\n").is_err());
        assert!(matches!(goldens("[[item]\n"), Err(FormatError::Syntax { .. })));
    }
}
