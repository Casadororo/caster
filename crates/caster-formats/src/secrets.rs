//! The secret lint (architecture §6.6): private-key blocks, common provider token prefixes, bearer and basic auth
//! headers, and long high-entropy strings next to `token`, `key`, `secret` or `password`. A hit names the
//! pattern class and the line, never the value.
//!
//! Every write of free text that ends up committed or in the ops dir passes [`scan`] first: the fallible writers
//! of this crate refuse with [`crate::FormatError::Secret`], [`guard`] gives the op error `SECRET_DETECTED`, and
//! the writers whose frozen signature cannot fail replace each matched value with a `[redacted: <class>]` marker
//! ([`redact`]), so a secret never reaches the file either way.

use crate::FormatError;
use caster_contracts::{CasterError, ErrorCode};
use regex::Regex;
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;

/// One secret found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[non_exhaustive]
pub struct SecretHit {
    /// The pattern class, for example `private key` or `bearer token`.
    pub class: &'static str,
    /// The 1-based line.
    pub line: u32,
}

impl SecretHit {
    pub fn new(class: &'static str, line: u32) -> Self {
        Self { class, line }
    }
}

/// A PEM or PuTTY private key.
pub const PRIVATE_KEY: &str = "private key";
/// A GitHub personal, OAuth, app or refresh token.
pub const GITHUB_TOKEN: &str = "github token";
/// A GitLab personal access token.
pub const GITLAB_TOKEN: &str = "gitlab token";
/// An AWS access key ID.
pub const AWS_ACCESS_KEY: &str = "aws access key";
/// A Slack bot, user or app token.
pub const SLACK_TOKEN: &str = "slack token";
/// An incoming-webhook URL that carries its own secret path.
pub const WEBHOOK_URL: &str = "webhook url";
/// A model-provider, payment-provider or cloud API key with a known prefix.
pub const API_KEY: &str = "api key";
/// A package-registry publish token.
pub const REGISTRY_TOKEN: &str = "registry token";
/// A signed JSON web token.
pub const JWT: &str = "json web token";
/// An `Authorization` header's bearer credential.
pub const BEARER_TOKEN: &str = "bearer token";
/// An `Authorization` header's basic credential (base64 of a user and a password).
pub const BASIC_AUTH: &str = "basic auth";
/// A URL with a password in its user-info part.
pub const URL_CREDENTIALS: &str = "url credentials";
/// A long high-entropy value next to `token`, `key`, `secret`, `password` or `credential`.
pub const HIGH_ENTROPY: &str = "high-entropy secret";
/// The credential of an `Authorization` or `Proxy-Authorization` header of any scheme, or a cookie value.
pub const AUTH_HEADER: &str = "authorization header";
/// A short password in an assignment (`password: <value>`).
pub const PASSWORD: &str = "password assignment";

/// Every pattern class [`scan`] reports.
pub const CLASSES: &[&str] = &[
    PRIVATE_KEY,
    GITHUB_TOKEN,
    GITLAB_TOKEN,
    AWS_ACCESS_KEY,
    SLACK_TOKEN,
    WEBHOOK_URL,
    API_KEY,
    REGISTRY_TOKEN,
    JWT,
    BEARER_TOKEN,
    BASIC_AUTH,
    URL_CREDENTIALS,
    HIGH_ENTROPY,
    AUTH_HEADER,
    PASSWORD,
];

/// One pattern: its class, the regex, the capture group holding the secret value (0 for the whole match), and
/// an optional test the value must pass, which keeps prose and placeholders out.
struct Pattern {
    class: &'static str,
    re: Regex,
    group: usize,
    check: Option<fn(&str) -> bool>,
}

fn pat(class: &'static str, re: &str, group: usize, check: Option<fn(&str) -> bool>) -> Pattern {
    Pattern {
        class,
        re: Regex::new(re).expect("secret pattern compiles"),
        group,
        check,
    }
}

static PATTERNS: LazyLock<Vec<Pattern>> = LazyLock::new(|| {
    vec![
        // The key header; redaction extends to the matching footer (see `redaction_end`).
        pat(
            PRIVATE_KEY,
            r"-----BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY(?: BLOCK)?-----",
            0,
            None,
        ),
        pat(PRIVATE_KEY, r"PuTTY-User-Key-File-[0-9]+:", 0, None),
        pat(GITHUB_TOKEN, r"\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{36,}\b", 0, None),
        pat(GITHUB_TOKEN, r"\bgithub_pat_[A-Za-z0-9_]{22,}", 0, None),
        pat(GITLAB_TOKEN, r"\bglpat-[A-Za-z0-9_\-]{20,}", 0, None),
        pat(AWS_ACCESS_KEY, r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b", 0, None),
        pat(SLACK_TOKEN, r"\bxox[abposre]-[A-Za-z0-9\-]{10,}", 0, None),
        pat(SLACK_TOKEN, r"\bxapp-[0-9]+-[A-Za-z0-9\-]{10,}", 0, None),
        pat(
            WEBHOOK_URL,
            r"(?i)https://hooks\.slack\.com/services/[A-Za-z0-9/_\-]{20,}",
            0,
            None,
        ),
        pat(
            WEBHOOK_URL,
            r"(?i)https://discord(?:app)?\.com/api/webhooks/[0-9]+/[A-Za-z0-9_\-]{20,}",
            0,
            None,
        ),
        pat(
            API_KEY,
            r"\bsk-(?:ant-|proj-|svcacct-|admin-)?[A-Za-z0-9_\-]{20,}",
            0,
            Some(letters_and_digits),
        ),
        pat(API_KEY, r"\b[rs]k_(?:live|test)_[A-Za-z0-9]{16,}", 0, None),
        pat(API_KEY, r"\bAIza[0-9A-Za-z_\-]{35}", 0, None),
        pat(API_KEY, r"\bhf_[A-Za-z0-9]{34,}\b", 0, None),
        pat(API_KEY, r"\bxai-[A-Za-z0-9]{40,}", 0, None),
        // Google OAuth access and refresh tokens.
        pat(API_KEY, r"\bya29\.[A-Za-z0-9_\-]{20,}", 0, None),
        pat(API_KEY, r"\b1//0[A-Za-z0-9_\-]{30,}", 0, None),
        pat(API_KEY, r"\bwhsec_[A-Za-z0-9+/=]{20,}", 0, None),
        pat(API_KEY, r"\bgsk_[A-Za-z0-9]{20,}", 0, None),
        pat(API_KEY, r"\br8_[A-Za-z0-9]{20,}", 0, None),
        pat(API_KEY, r"\bpplx-[A-Za-z0-9]{20,}", 0, None),
        pat(API_KEY, r"\bnvapi-[A-Za-z0-9_\-]{20,}", 0, None),
        pat(API_KEY, r"\bSG\.[A-Za-z0-9_\-]{16,}\.[A-Za-z0-9_\-]{16,}", 0, None),
        pat(API_KEY, r"\bshp(?:at|ca|pa|ss)_[a-fA-F0-9]{32}\b", 0, None),
        pat(REGISTRY_TOKEN, r"\bdckr_pat_[A-Za-z0-9_\-]{20,}", 0, None),
        pat(REGISTRY_TOKEN, r"\bnpm_[A-Za-z0-9]{36}\b", 0, None),
        pat(REGISTRY_TOKEN, r"\bpypi-AgE[A-Za-z0-9_\-]{50,}", 0, None),
        pat(
            JWT,
            r"\beyJ[A-Za-z0-9_\-]{10,}\.eyJ[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}",
            0,
            None,
        ),
        pat(
            BEARER_TOKEN,
            r"(?i)\bbearer\s+([A-Za-z0-9\-._~+/]{16,}=*)",
            1,
            Some(token_like),
        ),
        pat(
            BASIC_AUTH,
            r"(?i)\bbasic\s+([A-Za-z0-9+/]{8,}={0,2})",
            1,
            Some(basic_credential),
        ),
        // A password after a user, or after an empty one (`redis://:pw@host`).
        pat(
            URL_CREDENTIALS,
            r#"(?i)\b[a-z][a-z0-9+.\-]*://[^/\s:@'"<>]*:([^/\s@'"<>]+)@"#,
            1,
            Some(not_placeholder),
        ),
        // A token alone in the user-info part (`https://<token>@github.com/o/r.git`).
        pat(
            URL_CREDENTIALS,
            r#"(?i)\b[a-z][a-z0-9+.\-]*://([A-Za-z0-9_\-.~]{20,})@"#,
            1,
            Some(letters_and_digits),
        ),
        pat(
            AUTH_HEADER,
            r"(?im)\b(?:proxy-)?authorization\s*:\s*(?:[A-Za-z]+\s+)?([A-Za-z0-9\-._~+/]{16,}=*)",
            1,
            Some(token_like),
        ),
        pat(
            AUTH_HEADER,
            r"(?im)\b(?:set-)?cookie\s*:\s*[A-Za-z0-9_\-.]+=([^;\s]{16,})",
            1,
            Some(token_like),
        ),
        pat(
            PASSWORD,
            r#"(?i)(?:\b|_)(?:password|passwd|pwd)["']?\s*(?:=>|:=|[:=])\s*["']?([^\s"',;]{6,})"#,
            1,
            Some(password_value),
        ),
        pat(
            HIGH_ENTROPY,
            r#"(?i)[A-Za-z0-9_.\-]*(?:token|secret|passw(?:or)?d|pwd|key|credential)s?["']?(?:\s*(?:=>|:=|[:=])\s*|\s+)["']?([A-Za-z0-9+/_\-.~]{20,}={0,2})"#,
            1,
            Some(high_entropy),
        ),
    ]
});

/// The footer that ends a private-key block.
static KEY_FOOTER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"-----END (?:[A-Z0-9]+ )*PRIVATE KEY(?: BLOCK)?-----").expect("footer compiles"));

/// The secrets in `text`, one hit per class and line, sorted by line then class. A hit carries the class and the
/// line only.
pub fn scan(text: &str) -> Vec<SecretHit> {
    let starts = line_starts(text);
    let mut hits: BTreeSet<(u32, &'static str)> = BTreeSet::new();
    for m in matches(text) {
        hits.insert((line_of(&starts, m.start), m.class));
    }
    hits.into_iter()
        .map(|(line, class)| SecretHit::new(class, line))
        .collect()
}

/// `SECRET_DETECTED`, naming the first hit's class, on any hit.
pub fn guard(text: &str) -> Result<(), CasterError> {
    match scan(text).first() {
        None => Ok(()),
        Some(hit) => Err(CasterError::new(
            ErrorCode::SecretDetected,
            format!("the text matches the {} pattern on line {}", hit.class, hit.line),
        )),
    }
}

/// [`FormatError::Secret`], naming the first hit's class, on any hit: the check the fallible writers of this
/// crate run on the text they write.
pub fn check(text: &str) -> Result<(), FormatError> {
    match scan(text).first() {
        None => Ok(()),
        Some(hit) => Err(FormatError::Secret { class: hit.class }),
    }
}

/// `text` with every secret value replaced by `[redacted: <class>]`. A private key is replaced from its header to
/// its footer, or to the end of the text when the footer is missing. Text without a hit is returned unchanged.
pub fn redact(text: &str) -> String {
    let mut spans: Vec<(usize, usize, &'static str)> = matches(text)
        .into_iter()
        .map(|m| {
            let end = if m.class == PRIVATE_KEY {
                redaction_end(text, m.end)
            } else {
                m.end
            };
            (m.start, end, m.class)
        })
        .collect();
    if spans.is_empty() {
        return text.to_string();
    }
    spans.sort_by_key(|s| (s.0, std::cmp::Reverse(s.1)));
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (start, end, class) in spans {
        if end <= at {
            continue;
        }
        let start = start.max(at);
        out.push_str(&text[at..start]);
        out.push_str("[redacted: ");
        out.push_str(class);
        out.push(']');
        at = end;
    }
    out.push_str(&text[at..]);
    out
}

/// Where the redaction of a private key whose header ends at `from` ends: after its footer, or at the end.
fn redaction_end(text: &str, from: usize) -> usize {
    KEY_FOOTER.find_at(text, from).map_or(text.len(), |f| f.end())
}

/// One secret value: its byte span and class.
struct Match {
    start: usize,
    end: usize,
    class: &'static str,
}

fn matches(text: &str) -> Vec<Match> {
    let mut out = Vec::new();
    for p in PATTERNS.iter() {
        for caps in p.re.captures_iter(text) {
            let Some(value) = caps.get(p.group) else { continue };
            if p.check.is_some_and(|ok| !ok(value.as_str())) {
                continue;
            }
            out.push(Match {
                start: value.start(),
                end: value.end(),
                class: p.class,
            });
        }
    }
    out
}

fn line_starts(text: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect()
}

fn line_of(starts: &[usize], offset: usize) -> u32 {
    let line = starts.partition_point(|&s| s <= offset);
    u32::try_from(line).unwrap_or(u32::MAX)
}

fn letters_and_digits(v: &str) -> bool {
    v.chars().any(|c| c.is_ascii_digit()) && v.chars().any(|c| c.is_ascii_alphabetic())
}

/// A bearer value that looks like a credential rather than a word: digits and letters, or long.
fn token_like(v: &str) -> bool {
    letters_and_digits(v) || v.len() >= 40
}

/// A value that is not an obvious placeholder (`$PASS`, `${PASS}`, `<password>`, `%PASS%`, `***`).
fn not_placeholder(v: &str) -> bool {
    !(v.starts_with('$')
        || v.starts_with('<')
        || v.starts_with('%')
        || v.starts_with('{')
        || v.chars().all(|c| c == '*' || c == 'x' || c == 'X'))
}

/// A literal password rather than code or prose: no placeholder, no expression (`os.environ[...]`,
/// `self.password`, `getpass()`), and not a type or keyword.
fn password_value(v: &str) -> bool {
    const WORDS: &[&str] = &[
        "null",
        "none",
        "true",
        "false",
        "required",
        "optional",
        "string",
        "empty",
        "redacted",
        "hidden",
        "secret",
        "password",
        "undefined",
        "changeit",
    ];
    not_placeholder(v)
        && !v.contains(['(', '[', '{', '.', '$', '<', '%', '`'])
        && !WORDS.contains(&v.to_ascii_lowercase().as_str())
        && !v.starts_with("[redacted")
}

/// A basic-auth value: base64 of a printable `user:password`.
fn basic_credential(v: &str) -> bool {
    match base64_decode(v) {
        Some(bytes) => {
            let printable = bytes.iter().all(|b| (0x20..0x7f).contains(b));
            printable && bytes.iter().position(|&b| b == b':').is_some_and(|i| i > 0)
        }
        None => false,
    }
}

/// A long value with letters and digits and a Shannon entropy of 3.5 bits per character or more. Paths and URLs
/// (a `/` together with a `.`) are not secrets.
fn high_entropy(v: &str) -> bool {
    if v.len() < 20 || !letters_and_digits(v) {
        return false;
    }
    if v.contains('/') && v.contains('.') {
        return false;
    }
    shannon_entropy(v) >= 3.5
}

/// Bits of entropy per character of `v`.
fn shannon_entropy(v: &str) -> f64 {
    let mut counts: HashMap<char, u32> = HashMap::new();
    let mut n = 0u32;
    for c in v.chars() {
        *counts.entry(c).or_insert(0) += 1;
        n += 1;
    }
    if n == 0 {
        return 0.0;
    }
    let n = f64::from(n);
    counts
        .values()
        .map(|&c| {
            let p = f64::from(c) / n;
            -p * p.log2()
        })
        .sum()
}

/// Standard base64 with optional padding; `None` when `v` is not valid base64.
fn base64_decode(v: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u32> {
        Some(u32::from(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        }))
    }
    let s = v.trim_end_matches('=').as_bytes();
    if s.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    for chunk in s.chunks(4) {
        let mut acc = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            acc |= val(c)? << (18 - 6 * i);
        }
        let bytes = acc.to_be_bytes();
        out.extend_from_slice(&bytes[1..chunk.len()]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_lint_base64_decoder() {
        assert_eq!(base64_decode("dXNlcjpwYXNz").as_deref(), Some(&b"user:pass"[..]));
        assert_eq!(base64_decode("YQ==").as_deref(), Some(&b"a"[..]));
        assert_eq!(base64_decode("YWI=").as_deref(), Some(&b"ab"[..]));
        assert_eq!(base64_decode("a"), None);
        assert_eq!(base64_decode("ab!d"), None);
    }

    #[test]
    fn secret_lint_entropy_measure() {
        assert!(shannon_entropy("aaaaaaaaaaaaaaaaaaaa") < 0.1);
        assert!(shannon_entropy("Zx81Qp0Lm2Rt7Vb4Nc6Kd9") > 3.5);
        assert_eq!(shannon_entropy(""), 0.0);
    }

    #[test]
    fn secret_lint_catches_the_shapes_the_release_review_listed() {
        // Assembled at run time, so this file holds no value the lint would refuse.
        let caught: Vec<String> = [
            ("xapp-", "1-A0123456789-0123456789012-abcdef0123456789"),
            ("ya29.", "a0AfH6SMBx3YyQkV7c2z9pQ1wErTyUiOp"),
            ("1//0", "gAbCdEfGhIjKlMnOpQrStUvWxYz0123456789"),
            ("whsec_", "MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw"),
            ("gsk_", "abcdefghijklmnopqrstuvwxyz012345"),
            ("r8_", "abcdefghijklmnopqrstuvwxyz012345"),
            ("pplx-", "abcdefghijklmnopqrstuvwxyz012345"),
            ("nvapi-", "abcdefghijklmnopqrstuvwxyz012345"),
            ("dckr_pat_", "abcdefghijklmnopqrstuvwxyz0"),
            ("SG.", "abcdefghijklmnopqrst.abcdefghijklmnopqrstuvwxyz012"),
            ("shpat_", "0123456789abcdef0123456789abcdef"),
            ("https://", "ab12cd34ef56gh78ij90kl12@github.com/o/r.git"),
            ("redis://:", "s3cretpass@cache:6379"),
            ("Authorization: ", "token0123456789abcdefXYZ"),
            ("Proxy-Authorization: ", "Digest 0123456789abcdefABCDEF"),
            ("Cookie: ", "session=0123456789abcdefABCDEF"),
            ("pass", "word: hunter2"),
            ("DB_PASS", "WORD=hunter22"),
        ]
        .iter()
        .map(|(a, b)| format!("{a}{b}"))
        .collect();
        for text in &caught {
            assert!(!scan(text).is_empty(), "missed: {text}");
            assert!(redact(text).contains("[redacted:"), "not redacted: {text}");
        }
        let prose = [
            "password: <yours>",
            "password = os.environ[\"DB_PASSWORD\"]",
            "password: ${DB_PASSWORD}",
            "the password: required",
            "Authorization: Bearer $TOKEN",
            "see https://example.com/@user",
        ];
        for text in prose {
            assert!(scan(text).is_empty(), "false hit: {text} -> {:?}", scan(text));
        }
    }

    #[test]
    fn secret_lint_line_numbers() {
        let starts = line_starts("a\nb\nc");
        assert_eq!(line_of(&starts, 0), 1);
        assert_eq!(line_of(&starts, 2), 2);
        assert_eq!(line_of(&starts, 4), 3);
    }
}
