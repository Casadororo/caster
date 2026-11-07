//! Property tests of the lexer (architecture §17): it never panics, and quoted words round-trip.

use caster_policy::Shell;
use caster_policy::lex::split;
use proptest::prelude::*;

const FRAGMENTS: &[&str] = &[
    "git ",
    "push",
    " ",
    ";",
    "&&",
    "||",
    "|",
    "&",
    "\n",
    "'",
    "\"",
    "`",
    "\\",
    "$(",
    ")",
    "(",
    "{",
    "}",
    "${",
    "$",
    "<<EOF\n",
    "EOF\n",
    "<<-'X'\n",
    "X\n",
    ">",
    ">>",
    "2>&1",
    "<",
    "sh -c ",
    "bash -c '",
    "pwsh -Command ",
    "cmd /c ",
    "eval ",
    "xargs ",
    "find . -exec ",
    "\\;",
    "$env:X=",
    "@'\n",
    "'@",
    "@\"\n",
    "\"@",
    "#",
    "<#",
    "#>",
    "$((",
    "))",
    "<(",
    ">(",
    "--%",
    "^",
    "%X%",
    "\u{e9}",
    "\u{65e5}\u{672c}",
    "\r\n",
    "$'",
    "\u{201c}",
    "-EncodedCommand ",
    "Zw==",
    "env -S ",
    "Start-Process ",
    "-ArgumentList ",
    ",",
];

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn lexer_never_panics_on_any_text(s in "(?s).{0,200}") {
        let _ = split(&s, Shell::Sh);
        let _ = split(&s, Shell::PowerShell);
    }

    #[test]
    fn lexer_never_panics_on_shell_fragments(parts in proptest::collection::vec(prop::sample::select(FRAGMENTS), 0..48)) {
        let s = parts.concat();
        let _ = split(&s, Shell::Sh);
        let _ = split(&s, Shell::PowerShell);
    }

    #[test]
    fn lexer_round_trips_single_quoted_words(words in proptest::collection::vec("[ -~\t]{0,12}", 1..8)) {
        let sh = words.iter().map(|w| format!("'{}'", w.replace('\'', "'\\''"))).collect::<Vec<_>>().join(" ");
        let segs = split(&format!("tool {sh}"), Shell::Sh).unwrap();
        prop_assert_eq!(segs.len(), 1);
        prop_assert_eq!(&segs[0].argv[1..], &words[..]);

        let ps = words.iter().map(|w| format!("'{}'", w.replace('\'', "''"))).collect::<Vec<_>>().join(" ");
        let segs = split(&format!("tool {ps}"), Shell::PowerShell).unwrap();
        prop_assert_eq!(segs.len(), 1);
        prop_assert_eq!(&segs[0].argv[1..], &words[..]);
    }

    #[test]
    fn lexer_round_trips_plain_words(words in proptest::collection::vec("[A-Za-z0-9_./:=@%+,-]{1,10}", 1..8)) {
        let segs = split(&format!("tool {}", words.join(" ")), Shell::Sh).unwrap();
        prop_assert_eq!(segs.len(), 1);
        prop_assert_eq!(&segs[0].argv[1..], &words[..]);
    }
}

#[test]
fn lexer_bounds_deep_nesting() {
    let parens = format!("{}x{}", "(".repeat(500), ")".repeat(500));
    let _ = split(&parens, Shell::Sh);
    let _ = split(&parens, Shell::PowerShell);
    let subst = format!("echo {}x{}", "$(".repeat(300), ")".repeat(300));
    assert!(split(&subst, Shell::Sh).is_err());
    let braces = format!("echo {}x{}", "${".repeat(300), "}".repeat(300));
    let _ = split(&braces, Shell::Sh);
    let wrappers = "sh -c '".repeat(20);
    let _ = split(&wrappers, Shell::Sh);
}
