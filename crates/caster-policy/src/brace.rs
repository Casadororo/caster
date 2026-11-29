//! Bash brace expansion of one unquoted word, as far as the rules need it: a word with `{a,b}` or `{1..3}` is the
//! several words bash makes of it, so `mv {x,caster.toml}` is `mv x caster.toml` and `rm -rf {x,../y}` names `../y`.
//!
//! Comma lists (nested, with a preamble and a postscript) and sequences of integers (with a step and zero padding)
//! or of letters of one case are expanded. A `{` that starts no brace expression stays as it is (`{}`, `{x}`), as in
//! bash. A sequence of letters of mixed case (`{Z..a}` spans `[`, `\` and `]`) or an expansion of more than
//! [`MAX_WORDS`] words (or a word with more than 64 `{`) is not expanded: [`expand`] gives `None` and the caller
//! treats the word as computed.

/// The most words one word may expand to, and the most `{` it may hold (each nests a call: a deep `{,{,{,..}}}`
/// must not exhaust the stack).
pub(crate) const MAX_WORDS: usize = 64;
const MAX_BRACES: usize = 64;

/// The words bash makes of `text` by brace expansion: `[text]` when it holds no brace expression, `None` when it
/// holds one this model does not expand.
pub(crate) fn expand(text: &str) -> Option<Vec<String>> {
    let chars: Vec<char> = text.chars().collect();
    if chars.iter().filter(|c| **c == '{').count() > MAX_BRACES {
        return None;
    }
    let out = expand_chars(&chars)?;
    (out.len() <= MAX_WORDS).then_some(out)
}

fn expand_chars(chars: &[char]) -> Option<Vec<String>> {
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '{'
            && let Some(j) = closing(chars, i)
        {
            let inner = &chars[i + 1..j];
            let alternatives: Vec<Vec<char>> = match top_level_commas(inner) {
                Some(parts) => parts.into_iter().map(|p| p.to_vec()).collect(),
                None => match sequence(&inner.iter().collect::<String>())? {
                    Some(seq) => seq.into_iter().map(|s| s.chars().collect()).collect(),
                    None => {
                        // Not a brace expression: bash leaves this `{` and looks further.
                        i += 1;
                        continue;
                    }
                },
            };
            let pre: String = chars[..i].iter().collect();
            let posts = expand_chars(&chars[j + 1..])?;
            let mut out = Vec::new();
            for alt in alternatives {
                for mid in expand_chars(&alt)? {
                    for post in &posts {
                        out.push(format!("{pre}{mid}{post}"));
                        if out.len() > MAX_WORDS {
                            return None;
                        }
                    }
                }
            }
            return Some(out);
        }
        i += 1;
    }
    Some(vec![chars.iter().collect()])
}

/// The index of the `}` that closes the `{` at `open`.
fn closing(chars: &[char], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (k, c) in chars.iter().enumerate().skip(open) {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(k);
                }
            }
            _ => {}
        }
    }
    None
}

/// The parts of a brace body split at its top-level commas; `None` when it has none.
fn top_level_commas(inner: &[char]) -> Option<Vec<&[char]>> {
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0usize, 0usize);
    for (k, c) in inner.iter().enumerate() {
        match c {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&inner[start..k]);
                start = k + 1;
            }
            _ => {}
        }
    }
    if parts.is_empty() {
        return None;
    }
    parts.push(&inner[start..]);
    Some(parts)
}

/// A sequence expression `x..y` or `x..y..step`: `Some(Some(words))` when it is one, `Some(None)` when the body
/// is not a sequence (bash leaves it as text), `None` when it is one this model does not expand.
fn sequence(inner: &str) -> Option<Option<Vec<String>>> {
    let parts: Vec<&str> = inner.split("..").collect();
    if !(2..=3).contains(&parts.len()) {
        return Some(None);
    }
    let int = |s: &str| -> Option<i64> {
        let digits = s.strip_prefix('-').unwrap_or(s);
        (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse().ok())
            .flatten()
    };
    let step = match parts.get(2) {
        Some(s) => match int(s) {
            Some(n) => n.unsigned_abs().max(1),
            None => return Some(None),
        },
        None => 1,
    };
    let count = |a: i64, b: i64| a.abs_diff(b) / step + 1;
    if let (Some(a), Some(b)) = (int(parts[0]), int(parts[1])) {
        if count(a, b) > MAX_WORDS as u64 {
            return None;
        }
        let padded = |s: &str| {
            let d = s.strip_prefix('-').unwrap_or(s);
            d.len() > 1 && d.starts_with('0')
        };
        let width = if padded(parts[0]) || padded(parts[1]) {
            parts[0].len().max(parts[1].len())
        } else {
            0
        };
        let words = (0..count(a, b))
            .map(|n| {
                let off = i128::from(n) * i128::from(step);
                let v = if a <= b {
                    i128::from(a) + off
                } else {
                    i128::from(a) - off
                };
                if v < 0 {
                    format!("-{:0w$}", v.unsigned_abs(), w = width.saturating_sub(1))
                } else {
                    format!("{v:0width$}")
                }
            })
            .collect();
        return Some(Some(words));
    }
    let letter = |s: &str| {
        let mut cs = s.chars();
        match (cs.next(), cs.next()) {
            (Some(c), None) if c.is_ascii_alphabetic() => Some(c),
            _ => None,
        }
    };
    let (Some(a), Some(b)) = (letter(parts[0]), letter(parts[1])) else {
        return Some(None);
    };
    if a.is_ascii_lowercase() != b.is_ascii_lowercase() {
        // `{Z..a}` runs through `[`, `\`, `]`, `^`, `_` and a backquote.
        return None;
    }
    // Two ASCII letters of one case: at most 26 of them.
    let (a, b) = (u64::from(a as u8), u64::from(b as u8));
    let words = (0..a.abs_diff(b) / step + 1)
        .map(|n| {
            let off = n * step;
            let v = if a <= b { a + off } else { a - off };
            char::from(v as u8).to_string()
        })
        .collect();
    Some(Some(words))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<String> {
        expand(text).unwrap_or_else(|| panic!("{text} expands"))
    }

    /// The forms bash expands, as `bash -c 'echo <text>'` prints them.
    #[test]
    fn brace_words_expand_as_bash_does() {
        assert_eq!(words("rm"), ["rm"]);
        assert_eq!(words("{a,b}"), ["a", "b"]);
        assert_eq!(words("x/{a,../y}/z"), ["x/a/z", "x/../y/z"]);
        assert_eq!(words("{a,b{c,d}}"), ["a", "bc", "bd"]);
        assert_eq!(words("x{,}y"), ["xy", "xy"]);
        assert_eq!(words("{.,..}"), [".", ".."]);
        assert_eq!(words(".{,.}"), [".", ".."]);
        assert_eq!(words("{a,b}{1,2}"), ["a1", "a2", "b1", "b2"]);
        assert_eq!(words("{1..3}"), ["1", "2", "3"]);
        assert_eq!(words("{3..1}"), ["3", "2", "1"]);
        assert_eq!(words("{01..3}"), ["01", "02", "03"]);
        assert_eq!(words("{-1..1}"), ["-1", "0", "1"]);
        assert_eq!(words("{a..c..2}"), ["a", "c"]);
        assert_eq!(words("{1..10..4}"), ["1", "5", "9"]);
        // Not brace expressions: left as they are, and a later one still expands.
        assert_eq!(words("{}"), ["{}"]);
        assert_eq!(words("{x}"), ["{x}"]);
        assert_eq!(words("{-..0}"), ["{-..0}"]);
        assert_eq!(words("{x}{a,b}"), ["{x}a", "{x}b"]);
        assert_eq!(words("{a{b,c}"), ["{ab", "{ac"]);
        assert_eq!(words("{{a,b}}"), ["{a}", "{b}"]);
        assert_eq!(words("a}b{"), ["a}b{"]);
    }

    /// What it does not expand: too many words, or a letter range across cases.
    #[test]
    fn brace_words_it_cannot_expand() {
        assert_eq!(expand("{1..65}"), None);
        assert_eq!(expand("{1..1000000000}"), None);
        assert_eq!(expand("{a,b}{c,d}{e,f}{g,h}{i,j}{k,l}{m,n}"), None);
        assert_eq!(expand("{Z..a}"), None);
        assert_eq!(words("{1..64}").len(), 64);
        let deep = format!("x/{}{}", "{,".repeat(5000), "}".repeat(5000));
        assert_eq!(expand(&deep), None);
    }
}
