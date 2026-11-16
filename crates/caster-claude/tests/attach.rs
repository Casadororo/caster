//! The hand-off helpers (app.md §3.9, §4.3): text made safe to paste, and the argv of the console that opens a
//! session. No test spawns `open_terminal`: its argv comes from the pure `open_terminal_argv`.

use caster_claude::attach::{
    CREATE_NEW_CONSOLE, is_bidi, open_terminal_argv, passes_own_handles, paste_bytes, sanitize,
};
use caster_contracts::ErrorCode;

/// A small deterministic generator (xorshift64), so the fuzz needs no dependency and every run is the same.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// A random string mixing printable text, every C0 and C1 control, DEL, escape sequences, line breaks and
/// non-ASCII text.
fn random_string(rng: &mut Rng) -> String {
    const PIECES: &[&str] = &[
        "\x1b[200~",
        "\x1b[201~",
        "\x1b[6n",
        "\x1b]0;title\x07",
        "\r\n",
        "\n\n",
        " ",
        "go",
        "Q3: yes",
        "é",
        "ç",
        "\u{2028}",
        "\u{202e}",
        "\u{2067}",
        "\u{feff}",
        "日本",
        "🙂",
    ];
    let len = rng.below(40);
    let mut s = String::new();
    for _ in 0..len {
        match rng.below(5) {
            0 => s.push(char::from_u32(rng.below(0x20) as u32).unwrap()),
            1 => s.push(char::from_u32(0x7f + rng.below(0x21) as u32).unwrap()),
            2 => s.push_str(PIECES[rng.below(PIECES.len() as u64) as usize]),
            3 => s.push(char::from_u32(0x20 + rng.below(0x5f) as u32).unwrap()),
            _ => s.push(char::from_u32(rng.below(0x3000) as u32).unwrap_or('?')),
        }
    }
    s
}

#[test]
fn attach_sanitize_has_no_control_characters() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut bad = 0usize;
    let mut cases = 0usize;
    for _ in 0..10_000 {
        let s = random_string(&mut rng);
        let one_line = sanitize(&s, false);
        let lines = sanitize(&s, true);
        bad += one_line.chars().filter(|c| c.is_control() && *c != '\t').count();
        bad += lines
            .chars()
            .filter(|c| c.is_control() && !matches!(c, '\t' | '\n'))
            .count();
        // The paste's own brackets are its only ESC.
        let pasted = paste_bytes(&s, true, true);
        let inner = pasted
            .strip_prefix("\x1b[200~")
            .and_then(|p| p.strip_suffix("\x1b[201~"))
            .unwrap();
        assert_eq!(inner, lines);
        bad += inner.chars().filter(|c| *c == '\x1b' || *c == '\r').count();
        assert_eq!(paste_bytes(&s, false, false), one_line);
        assert!(!lines.chars().chain(one_line.chars()).any(is_bidi), "{s:?}");
        // Only control and bidirectional characters go: the rest of the text stays, in order.
        let visible = |t: &str| {
            t.chars()
                .filter(|c| !c.is_control() && !c.is_whitespace() && !is_bidi(*c))
                .collect::<String>()
        };
        assert_eq!(visible(&one_line), visible(&s));
        assert_eq!(visible(&lines), visible(&s));
        cases += 1;
    }
    println!("sanitize fuzz: {cases} random strings, {bad} control characters other than tab and line feed");
    assert_eq!(cases, 10_000);
    assert_eq!(bad, 0);
}

#[test]
fn attach_sanitize_keeps_lines_only_when_asked() {
    // The cockpit's rule without newlines: one line, blank lines dropped.
    let hostile = "go\x1b[201~\rrm -rf\x07 x\n\tnext\x7f";
    assert_eq!(sanitize(hostile, false), "go[201~ rm -rf x \tnext");
    assert_eq!(paste_bytes(hostile, false, false), "go[201~ rm -rf x \tnext");
    // With them: CRLF and a lone CR are line feeds, inner blank lines stay, outer ones go.
    assert_eq!(
        sanitize("\r\n\nfirst\r\nsecond\rthird\n\n\x1b[31mfourth\x1b[0m\u{85}\n\n", true),
        "first\nsecond\nthird\n\n[31mfourth[0m"
    );
    assert_eq!(sanitize("\n \n\r", true), "");
    // Bidirectional overrides and isolates go; joiners and other format characters stay.
    assert_eq!(
        sanitize("send \u{202e}txt.exe\u{202c} \u{2066}x\u{2069} 👨\u{200d}👩", false),
        "send txt.exe x 👨\u{200d}👩"
    );
    assert_eq!(
        paste_bytes("a\r\nb", true, true),
        "\x1b[200~a\nb\x1b[201~",
        "bracketed, with the line kept"
    );
}

#[test]
fn open_terminal_argv_is_attach_short() {
    assert_eq!(
        open_terminal_argv("", "a3f9c2").unwrap(),
        ["claude", "attach", "a3f9c2"],
        "an empty CLI is `claude`"
    );
    assert_eq!(
        open_terminal_argv(" claude ", " a3f9c2 ").unwrap(),
        ["claude", "attach", "a3f9c2"]
    );
    assert_eq!(
        open_terminal_argv("C:/tools/claude.exe", "77aa00bb").unwrap(),
        ["C:/tools/claude.exe", "attach", "77aa00bb"]
    );
    for bad in [
        "",
        "--resume",
        "-p",
        "a b",
        "a;b",
        "a&b",
        "../x",
        "a\"b",
        "a\nb",
        &"x".repeat(129),
    ] {
        let err = open_terminal_argv("claude", bad).unwrap_err();
        assert_eq!(err.code, ErrorCode::Usage, "{bad:?}");
    }
    assert_eq!(CREATE_NEW_CONSOLE, 0x10, "the Windows flag for a console of its own");
}

#[test]
fn open_terminal_refuses_to_pass_its_own_handles() {
    // No handle set (null or INVALID_HANDLE_VALUE): the child gets its new console's handles.
    assert!(!passes_own_handles([0, 0, 0]));
    assert!(!passes_own_handles([-1, 0, -1]));
    // Any handle set (a terminal, a pipe, a file): the child would use it and its window would stay blank.
    assert!(passes_own_handles([0, 0x5c, 0]));
    assert!(passes_own_handles([0x40, 0x44, 0x48]));
}
