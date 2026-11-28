//! Display names out of the engine's prompts (docs/design/specialists.md §5.1, R-SPEC-04).
//!
//! A display name is the owner's label for a specialist, for the app, the CLI, questions and the digest. A prompt
//! the engine writes calls the specialist by its ID instead: [`DisplayNames::substitute`] replaces each display
//! name with "the `<id>` specialist (`` `<id>` ``)", so a renamed specialist is still the same key and no step is
//! addressed as a persona. The ledger keeps the owner's words: only the text on its way to a step changes.
//!
//! **Matching.** A name matches whole words of the text, ignoring case, accents and the spacing between its words
//! ([`fold_name`]: [`crate::locale::norm_word`], then each letter without its accent). A word is a run of letters,
//! digits and `_`. A name glued to a word by `/` or `\`, or by `.`, `-`, `@` or `:` with a letter or digit on the
//! other side, or led by `-` or `.` (a flag, a dotfile), is part of a path, a file name, an identifier, a flag or
//! an address (`docs/<name>/guide.md`, `<name>.md`, `<name>-v2`, `--<name>`) and stays as written, so every path
//! and command a prompt names still works. The price: two names glued that way (`<A>/<B>`, `<A>-<B>`) stay too,
//! and a name in a script written without spaces (CJK, Thai) matches only where the text spaces it. At each place
//! the longest name wins (`Ana Maria` before `Ana`). A name is replaced wherever it is a whole word, so a display
//! name that is also an ordinary word of a prompt is replaced there too.
//!
//! **Not replaced:** a display name that is a specialist's ID, or `head`, once folded (it already is the key: a
//! display name equal to another specialist's ID is CFG034's error), and an empty one. Two specialists whose names
//! fold alike (also CFG034's error) are both named: "the `a` specialist (`` `a` ``) or the `b` specialist ...".
//!
//! Accents are folded for the Latin-1 and Latin Extended-A letters (the owner's languages: `á`, `ç`, `ñ`, `ø`,
//! `ł`, `ß`, ...) and combining marks are dropped, so a name typed precomposed or decomposed matches either way.
//! caster has no Unicode normalization tables, and adds no dependency for them.

use caster_contracts::config::SpecialistSection;
use std::collections::BTreeMap;

/// The characters that glue a name to the word beside it when a letter or a digit is on their far side: a file
/// name's extension, an identifier, an address, a scheme or a port.
const JOINERS: &[char] = &['.', '-', '@', ':'];
/// The joiners that glue a name they lead, whatever is before them: a flag (`--<name>`), a dotfile (`.<name>`).
const LEADERS: &[char] = &['.', '-'];
/// The path separators, which always glue: `docs/<name>` and `<name>/` are paths.
const SEPARATORS: &[char] = &['/', '\\'];

/// A name as display names are compared: [`crate::locale::norm_word`] (lower case, single spaces, no final `.` or
/// `!`), then each letter without its accent.
pub fn fold_name(s: &str) -> String {
    let mut out = String::new();
    for c in crate::locale::norm_word(s).chars() {
        push_folded(c, &mut out);
    }
    out
}

/// The specialists' display names, ready to be replaced in the text of a prompt.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DisplayNames {
    /// Each folded name and its replacement, the longest name first.
    names: Vec<(String, String)>,
}

impl DisplayNames {
    /// The display names of `specialists` (a project's `[specialists]`).
    pub fn new(specialists: &BTreeMap<String, SpecialistSection>) -> Self {
        let ids: Vec<String> = specialists
            .keys()
            .map(|id| fold_name(id))
            .chain([crate::owner::HEAD.to_string()])
            .collect();
        let mut by_name: BTreeMap<String, Vec<&str>> = BTreeMap::new();
        for (id, s) in specialists {
            let name = fold_name(&s.name);
            if name.chars().any(char::is_alphanumeric) && !ids.contains(&name) {
                by_name.entry(name).or_default().push(id);
            }
        }
        let mut names: Vec<(String, String)> = by_name
            .into_iter()
            .map(|(name, ids)| {
                let said: Vec<String> = ids.iter().map(|id| format!("the {id} specialist (`{id}`)")).collect();
                (name, said.join(" or "))
            })
            .collect();
        names.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
        Self { names }
    }

    /// Whether there is no name to replace: the text of every prompt stays as it is.
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// `text` with every display name replaced by its specialist's ID wording (see the module documentation).
    pub fn substitute(&self, text: &str) -> String {
        if self.names.is_empty() {
            return text.to_string();
        }
        let (folded, units) = units(text);
        let mut out = String::with_capacity(text.len());
        let mut copied = 0;
        let mut i = 0;
        while i < units.len() {
            if let Some((last, said)) = self.match_at(text, &folded, &units, i) {
                out.push_str(&text[copied..units[i].start]);
                out.push_str(said);
                copied = units[last].end;
                i = last + 1;
            } else {
                i += 1;
            }
        }
        out.push_str(&text[copied..]);
        out
    }

    /// The longest name that starts at unit `i` and ends at a unit's end, on word boundaries: the index of its
    /// last unit and its replacement.
    fn match_at(&self, text: &str, folded: &str, units: &[Unit], i: usize) -> Option<(usize, &str)> {
        let u = &units[i];
        if !starts_word(text, u.start) {
            return None;
        }
        let rest = &folded[u.at..];
        self.names.iter().find_map(|(name, said)| {
            if !rest.starts_with(name.as_str()) {
                return None;
            }
            let end = u.at + name.len();
            // The first unit past the name: the name must end where a unit ends.
            let next = units.partition_point(|x| x.at < end);
            let on_unit = units.get(next).map_or(end == folded.len(), |x| x.at == end);
            let last = next.checked_sub(1)?;
            (on_unit && last >= i && ends_word(text, units[last].end)).then_some((last, said.as_str()))
        })
    }
}

/// `text` with every display name of `specialists` replaced by its specialist's ID wording
/// ([`DisplayNames::substitute`]).
pub fn substitute_display_names(text: &str, specialists: &BTreeMap<String, SpecialistSection>) -> String {
    DisplayNames::new(specialists).substitute(text)
}

/// One character of a text as names are compared: where its folded form starts in the folded text, and its bytes
/// in the text. A run of whitespace is one unit (one space), and a combining mark belongs to the unit before it.
#[derive(Debug, Clone, Copy)]
struct Unit {
    at: usize,
    start: usize,
    end: usize,
}

/// The folded text and its units.
fn units(text: &str) -> (String, Vec<Unit>) {
    let mut folded = String::with_capacity(text.len());
    let mut units: Vec<Unit> = Vec::new();
    let mut space = false;
    for (start, c) in text.char_indices() {
        let end = start + c.len_utf8();
        // A whitespace after whitespace, or a combining mark after anything, joins the unit before it.
        let joins = if c.is_whitespace() { space } else { is_combining(c) };
        if joins && let Some(u) = units.last_mut() {
            u.end = end;
            continue;
        }
        space = c.is_whitespace();
        units.push(Unit {
            at: folded.len(),
            start,
            end,
        });
        if space {
            folded.push(' ');
        } else {
            push_folded(c, &mut folded);
        }
    }
    (folded, units)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether a name may start at byte `at` of `text`: nothing before it is part of the same word.
fn starts_word(text: &str, at: usize) -> bool {
    let mut before = text[..at].chars().rev();
    match before.next() {
        None => true,
        Some(c) if is_word(c) || is_combining(c) || SEPARATORS.contains(&c) || LEADERS.contains(&c) => false,
        Some(c) if JOINERS.contains(&c) => !before.next().is_some_and(is_word),
        Some(_) => true,
    }
}

/// Whether a name may end at byte `at` of `text`: nothing after it is part of the same word.
fn ends_word(text: &str, at: usize) -> bool {
    let mut after = text[at..].chars();
    match after.next() {
        None => true,
        Some(c) if is_word(c) || is_combining(c) || SEPARATORS.contains(&c) => false,
        Some(c) if JOINERS.contains(&c) => !after.next().is_some_and(is_word),
        Some(_) => true,
    }
}

/// Appends `c` folded: lower case, its accent dropped.
fn push_folded(c: char, out: &mut String) {
    for l in c.to_lowercase() {
        if is_combining(l) {
            continue;
        }
        match unaccented(l) {
            Some(base) => out.push_str(base),
            None => out.push(l),
        }
    }
}

/// The combining diacritical marks (the accents of a decomposed letter).
fn is_combining(c: char) -> bool {
    matches!(c, '\u{0300}'..='\u{036F}' | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}' | '\u{20D0}'..='\u{20FF}' | '\u{FE20}'..='\u{FE2F}')
}

/// A lower-case letter of Latin-1 or Latin Extended-A without its accent, and the final sigma as the other sigma
/// (lower-casing a whole word writes the one, a letter at a time the other); `None` for any other character.
fn unaccented(c: char) -> Option<&'static str> {
    Some(match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'æ' => "ae",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'ð' | 'ď' | 'đ' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'ĥ' | 'ħ' => "h",
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'ĳ' => "ij",
        'ĵ' => "j",
        'ķ' => "k",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
        'œ' => "oe",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'ś' | 'ŝ' | 'ş' | 'š' => "s",
        'ς' => "σ",
        'ß' => "ss",
        'ţ' | 'ť' | 'ŧ' => "t",
        'þ' => "th",
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'ŵ' => "w",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Specialists by (ID, display name).
    fn team(names: &[(&str, &str)]) -> BTreeMap<String, SpecialistSection> {
        names
            .iter()
            .map(|(id, name)| {
                let mut s = SpecialistSection::default();
                s.name = (*name).to_string();
                ((*id).to_string(), s)
            })
            .collect()
    }

    const ALPHA: &str = "the alpha specialist (`alpha`)";
    const HEAD: &str = "the head specialist (`head`)";

    #[test]
    fn substitution_ignores_case_and_accents_whole_word() {
        let names = DisplayNames::new(&team(&[("head", "Lead"), ("alpha", "Ana Maria"), ("beta", "Ágata")]));
        let beta = "the beta specialist (`beta`)";
        for (text, want) in [
            ("Ana Maria writes the guide.", format!("{ALPHA} writes the guide.")),
            ("ANA  MARIA, then LEAD.", format!("{ALPHA}, then {HEAD}.")),
            ("ana\nmaria", ALPHA.to_string()),
            ("Ána María and ágata", format!("{ALPHA} and {beta}")),
            // Decomposed accents (a letter, then a combining mark) match the precomposed name.
            ("A\u{301}na Mari\u{301}a, Agata\u{303}", format!("{ALPHA}, {beta}")),
            ("AGATA's notes (lead)", format!("{beta}'s notes ({HEAD})")),
            (
                "Ask lead: then Lead! Lead.",
                format!("Ask {HEAD}: then {HEAD}! {HEAD}."),
            ),
            ("`lead` - Lead -- \"Ágata\"", format!("`{HEAD}` - {HEAD} -- \"{beta}\"")),
        ] {
            assert_eq!(names.substitute(text), want, "{text:?}");
        }
        // The output carries no name, so a second pass changes nothing.
        let once = names.substitute("Lead and Ana Maria");
        assert_eq!(names.substitute(&once), once);
        assert_eq!(
            substitute_display_names("Lead", &team(&[("head", "Lead")])),
            HEAD,
            "the one-off form"
        );
    }

    #[test]
    fn display_name_is_not_replaced_inside_longer_word() {
        let names = DisplayNames::new(&team(&[("head", "Lead"), ("alpha", "Ana"), ("gamma", "Ana Maria")]));
        // The longest name wins where two start at one place.
        assert_eq!(
            names.substitute("Ana Maria and Ana"),
            "the gamma specialist (`gamma`) and the alpha specialist (`alpha`)"
        );
        for text in [
            "Banana",
            "Leader",
            "misleading",
            "Ana2",
            "ana_maria",
            "_lead",
            "docs/ana/guide.md",
            "docs\\lead",
            "lead/",
            "ana.md",
            "lead-time",
            "x-lead",
            "lead@example",
            "http:lead",
            "Anamaria",
            "Ana Mariana",
            // A flag, a dotfile, a name after a letter with a combining mark.
            "--lead",
            "-lead",
            ".lead",
            "x\u{301}lead",
        ] {
            let want = if text == "Ana Mariana" {
                "the alpha specialist (`alpha`) Mariana".to_string()
            } else {
                text.to_string()
            };
            assert_eq!(names.substitute(text), want, "{text:?}");
        }
        // A name whose fold is an ID (its own, or `head`) is the key already; an empty one is no name.
        let names = DisplayNames::new(&team(&[("head", "HEAD"), ("alpha", "Álpha"), ("beta", " ")]));
        assert!(names.is_empty(), "{names:?}");
        assert_eq!(names.substitute("Álpha and HEAD"), "Álpha and HEAD");
        assert!(DisplayNames::new(&BTreeMap::new()).is_empty());
        // Names that fold alike (CFG034 refuses them) name both specialists.
        let names = DisplayNames::new(&team(&[("alpha", "José"), ("beta", "jose")]));
        assert_eq!(
            names.substitute("JOSE"),
            "the alpha specialist (`alpha`) or the beta specialist (`beta`)"
        );
    }

    #[test]
    fn fold_name_drops_case_spacing_and_accents() {
        assert_eq!(fold_name("  Ána   MARÍA. "), "ana maria");
        assert_eq!(fold_name("Ça\u{301}va Łódź Straße Œuvre"), "cava lodz strasse oeuvre");
        assert_eq!(fold_name("İz"), "iz");
        assert_eq!(fold_name("Ωμέγα"), "ωμέγα", "outside Latin, only the case folds");
        // A final sigma folds as the text's capital does, so a Greek name matches its all-caps form.
        assert_eq!(fold_name("Σίσυφος"), "σίσυφοσ");
        let names = DisplayNames::new(&team(&[("alpha", "Σίσυφος")]));
        assert_eq!(names.substitute("ΣΊΣΥΦΟΣ, Σίσυφος"), format!("{ALPHA}, {ALPHA}"));
    }
}
