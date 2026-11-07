//! The leak lint (architecture §12.4): an executor sees no term of the primary side.
//!
//! The static [`TERMS`] and the caller's extra terms (the ops root, the agent home, the user config dir, the
//! primary repository's absolute path and the project's `forbidden_terms`) are matched case-insensitively as
//! substrings. Path separators are compared loosely, so a path term also matches its backslash, JSON-escaped and
//! MSYS (`/c/...`) spellings.

pub use caster_contracts::LEAK_TERMS as TERMS;
use caster_contracts::flow::LintFinding;

/// The rule ID of a leak found outside a brief (a brief's leak is `BR008`).
pub const RULE: &str = "LEAK";

/// The static [`TERMS`] plus `extra`, matched case-insensitively. One finding per line and term, in line order;
/// empty extra terms are ignored.
pub fn scan(text: &str, extra: &[String]) -> Vec<LintFinding> {
    let terms = Terms::new(extra);
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let hay = normalize(line);
        for t in &terms.0 {
            if t.variants.iter().any(|v| hay.contains(v.as_str())) {
                let n = u32::try_from(i + 1).unwrap_or(u32::MAX);
                out.push(LintFinding::new(
                    RULE,
                    format!("contains the forbidden term `{}`", t.shown),
                    Some(n),
                ));
            }
        }
    }
    out
}

/// The term list: each term as given (for the message) and its normalised spellings.
struct Terms(Vec<Term>);

struct Term {
    shown: String,
    variants: Vec<String>,
}

impl Terms {
    fn new(extra: &[String]) -> Self {
        let mut out: Vec<Term> = Vec::new();
        let given = TERMS.iter().map(|t| (*t).to_string()).chain(extra.iter().cloned());
        for raw in given {
            let shown = raw.trim().to_string();
            let mut base = normalize(&shown);
            if base.len() > 1 {
                base = base.trim_end_matches('/').to_string();
            }
            if base.is_empty() {
                continue;
            }
            if out.iter().any(|t| t.variants.first() == Some(&base)) {
                continue;
            }
            let mut variants = vec![base.clone()];
            variants.extend(msys_twin(&base));
            out.push(Term { shown, variants });
        }
        Terms(out)
    }
}

/// Lowercase, backslashes as slashes, and runs of slashes collapsed, so `C:\\Users\\x` (JSON-escaped),
/// `C:\Users\x` and `c:/users/x` compare equal.
fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last_slash = false;
    for c in s.chars() {
        let c = if c == '\\' { '/' } else { c };
        if c == '/' {
            if last_slash {
                continue;
            }
            last_slash = true;
        } else {
            last_slash = false;
        }
        out.extend(c.to_lowercase());
    }
    out
}

/// The other spelling of a Windows drive path: `c:/x` and `/c/x`.
fn msys_twin(p: &str) -> Option<String> {
    let b = p.as_bytes();
    if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'/' {
        return Some(format!("/{}{}", char::from(b[0]), &p[2..]));
    }
    if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b'/' {
        return Some(format!("{}:{}", char::from(b[1]), &p[2..]));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leak_lint_normalises_paths() {
        assert_eq!(normalize(r"C:\\Users\\Me"), "c:/users/me");
        assert_eq!(msys_twin("c:/users/me").as_deref(), Some("/c/users/me"));
        assert_eq!(msys_twin("/d/work").as_deref(), Some("d:/work"));
        assert_eq!(msys_twin("relative/path"), None);
    }
}
