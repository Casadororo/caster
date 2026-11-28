//! Owner state from the ledger, and owner-act recognition in prompts (architecture §10.5).
//!
//! Every reader here ignores an `owner.act` line without a provenance: such a line is not an owner act (§6.5).
//! [`match_owner_act`] only recognises the act a prompt is; whether the prompt may make one (no agent marker, no
//! print or SDK entrypoint, no relay marker) is the UserPromptSubmit handler's check, and the provenance is its
//! to fill.

use caster_contracts::config::{OwnerSection, ProjectConfig};
use caster_contracts::ledger::{ActKind, Event, LedgerLine, OwnerAct};
use caster_contracts::locale::Locale;
use caster_contracts::state::HoldState;

/// The owner acts of `events` that carry a provenance, in ledger order, with their lines.
fn acts(events: &[LedgerLine]) -> impl Iterator<Item = (&LedgerLine, &OwnerAct)> {
    events.iter().filter_map(|l| match &l.event {
        Event::OwnerAct(a) if a.provenance.is_some() => Some((l, a)),
        _ => None,
    })
}

/// The hold after replaying the owner's hold and go acts in ledger order. A hold while one is active keeps its
/// start and takes the newer reason, when it gives one.
pub fn hold_state(events: &[LedgerLine]) -> HoldState {
    let mut h = HoldState::default();
    for (line, act) in acts(events) {
        match act.act {
            ActKind::Hold => {
                if !h.active {
                    h.active = true;
                    h.since = Some(line.ts);
                    h.reason = None;
                }
                if let Some(r) = act.reason.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
                    h.reason = Some(r.to_string());
                }
            }
            ActKind::Go => h = HoldState::default(),
            _ => {}
        }
    }
    h
}

/// Whether an owner gate is signed off.
pub fn signed_off(events: &[LedgerLine], gate: &str) -> bool {
    let gate = gate.trim();
    !gate.is_empty()
        && acts(events).any(|(_, a)| a.act == ActKind::Signoff && a.gate.as_deref().map(str::trim) == Some(gate))
}

/// Whether `allow_protected` acts for slice `id` cover every one of `paths` (repository-relative, `/` or `\`
/// separated). An act without paths covers every protected path of the slice; an act's paths are globs in which
/// `*` stays inside one directory and `**` crosses them. With no act for the slice, nothing is covered.
pub fn allowed_protected(events: &[LedgerLine], id: &str, paths: &[String]) -> bool {
    let id = id.trim();
    let mine: Vec<&OwnerAct> = acts(events)
        .filter(|(_, a)| a.act == ActKind::AllowProtected && a.id.as_deref().map(str::trim) == Some(id))
        .map(|(_, a)| a)
        .collect();
    if id.is_empty() || mine.is_empty() {
        return false;
    }
    if mine.iter().any(|a| a.paths.iter().all(|p| p.trim().is_empty())) {
        return true;
    }
    let globs: Vec<globset::GlobMatcher> = mine
        .iter()
        .flat_map(|a| a.paths.iter())
        .filter_map(|p| {
            let p = normalise_path(p);
            globset::GlobBuilder::new(&p)
                .literal_separator(true)
                .build()
                .ok()
                .map(|g| g.compile_matcher())
        })
        .collect();
    paths.iter().all(|p| {
        let p = normalise_path(p);
        globs.iter().any(|g| g.is_match(&p))
    })
}

/// `a\b` and `./a/b` as `a/b`.
fn normalise_path(p: &str) -> String {
    let p = p.trim().replace('\\', "/");
    let mut s = p.as_str();
    while let Some(rest) = s.strip_prefix("./") {
        s = rest;
    }
    s.to_string()
}

/// Whether an `attest_private` act covers this exact remote URL (§8.3 `push`). A changed URL needs a new act.
pub fn attested_private(events: &[LedgerLine], remote_url: &str) -> bool {
    let url = remote_url.trim();
    !url.is_empty()
        && acts(events)
            .any(|(_, a)| a.act == ActKind::AttestPrivate && a.remote_url.as_deref().map(str::trim) == Some(url))
}

/// The ID the Head goes by in a request (specialists §4, §5.1): `[specialists.head]`'s, and the Head's when the
/// project declares no specialist (it then runs as in 0.2, the Head alone).
pub const HEAD: &str = "head";

/// The number of a request ID: `R12`, `r12` and `R012` are 12. `None` for anything else, `R0` and an overflow.
pub fn request_number(id: &str) -> Option<u32> {
    let digits = id.trim().strip_prefix(['R', 'r'])?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u32>().ok().filter(|n| *n > 0)
}

/// The written form of request `n`: `R12`.
pub fn request_id(n: u32) -> String {
    format!("R{n}")
}

/// The ID the next request gets (specialists §5.1): one past the highest request ID that any `request` line of
/// the ledger names, with a provenance or not, so no ID is given twice; `None` once that is `R4294967295`. The
/// ledger is the only source: the caller reads it (rotated files too) and appends the act under the same ops-dir
/// lock.
pub fn next_request_id(events: &[LedgerLine]) -> Option<String> {
    let highest = events
        .iter()
        .filter_map(|l| match &l.event {
            Event::OwnerAct(a) if a.act == ActKind::Request => a.request.as_deref().and_then(request_number),
            _ => None,
        })
        .max()
        .unwrap_or(0);
    highest.checked_add(1).map(request_id)
}

/// The owner's request `id` (any written form of it): its act, when one with a provenance opened it.
pub fn request_act<'a>(events: &'a [LedgerLine], id: &str) -> Option<&'a OwnerAct> {
    let n = request_number(id)?;
    acts(events)
        .map(|(_, a)| a)
        .find(|a| a.act == ActKind::Request && a.request.as_deref().and_then(request_number) == Some(n))
}

/// The open requests, oldest first: `request` acts that no `cancel` act withdrew. A request leaves this list for
/// good; its intake outcome will close it too (specialists §5.1 `requests_open`).
pub fn open_requests(events: &[LedgerLine]) -> Vec<&OwnerAct> {
    let cancelled: Vec<u32> = acts(events)
        .filter(|(_, a)| a.act == ActKind::Cancel)
        .filter_map(|(_, a)| a.request.as_deref().and_then(request_number))
        .collect();
    let mut seen: Vec<u32> = Vec::new();
    acts(events)
        .map(|(_, a)| a)
        .filter(|a| a.act == ActKind::Request)
        .filter(|a| match a.request.as_deref().and_then(request_number) {
            Some(n) if !cancelled.contains(&n) && !seen.contains(&n) => {
                seen.push(n);
                true
            }
            _ => false,
        })
        .collect()
}

/// The specialist a request names by `name` (specialists §5.1), by ID: an ID (any case) first, so the stable key
/// always wins; else the display names, compared as CFG034 compares them ([`crate::locale::norm_word`]); `head`
/// is the Head's, declared or not. Paused specialists answer to their names too; refusing them is the caller's.
pub fn request_target(cfg: &ProjectConfig, name: &str) -> RequestTarget {
    let n = crate::locale::norm_word(name);
    if n.is_empty() {
        return RequestTarget::Unknown;
    }
    if n == HEAD || cfg.specialists.contains_key(&n) {
        return RequestTarget::One(n);
    }
    let named: Vec<String> = cfg
        .specialists
        .iter()
        .filter(|(_, s)| !s.name.trim().is_empty() && crate::locale::norm_word(&s.name) == n)
        .map(|(id, _)| id.clone())
        .collect();
    match named.as_slice() {
        [] => RequestTarget::Unknown,
        [one] => RequestTarget::One(one.clone()),
        _ => RequestTarget::Ambiguous(named),
    }
}

/// What a name in a request resolves to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestTarget {
    /// One specialist, by ID.
    One(String),
    /// No specialist answers to the name.
    Unknown,
    /// Several specialists share the display name (a config CFG034 refuses), by ID.
    Ambiguous(Vec<String>),
}

/// The owner act a trimmed prompt is, when it matches one exactly (architecture §10.4):
///
/// - a go word or a hold word (the locale's and `[owner]`'s, ignoring case and a final `.` or `!`), with an
///   optional reason after `:`, ` - `, ` — `, `--reason` or in final parentheses: `hold: waiting for CI`;
/// - a sign-off word and a gate: `signoff release-1`;
/// - `allow-protected <ID>`, optionally with `--path <glob>` pairs;
/// - `attest-private` (the handler fills the remote URL from the configured remote);
/// - `/caster:hold [reason]`, `/caster:go [reason]` and `/caster:signoff <gate> [reason]`;
/// - an answer, `Q<n>: <text>` (the text may span lines).
///
/// Anything else, including a go word inside a longer sentence, is no act. The returned act has no provenance.
pub fn match_owner_act(prompt: &str, loc: &Locale, extra: &OwnerSection) -> Option<OwnerAct> {
    let p = prompt.trim();
    if p.is_empty() {
        return None;
    }
    if let Some(a) = answer(p) {
        return Some(a);
    }
    if p.contains(['\n', '\r']) {
        return None;
    }
    if let Some(rest) = p.strip_prefix("/caster:") {
        return slash(rest);
    }
    let go: Vec<String> = norm_words(loc.go.iter().chain(&extra.go_words));
    let hold: Vec<String> = norm_words(loc.hold.iter().chain(&extra.hold_words));
    let (head, reason) = split_reason(p);
    let word = norm(head);
    if !word.is_empty() && go.contains(&word) {
        return Some(act(ActKind::Go, reason));
    }
    if !word.is_empty() && hold.contains(&word) {
        return Some(act(ActKind::Hold, reason));
    }
    // `<sign-off word> <gate>`: the word's tokens, ignoring case, then exactly one gate token (which keeps its case).
    let head_tokens: Vec<&str> = head.trim().trim_end_matches(['.', '!']).split_whitespace().collect();
    for w in norm_words(loc.signoff.iter()) {
        let wt: Vec<&str> = w.split(' ').collect();
        let starts =
            head_tokens.len() == wt.len() + 1 && head_tokens.iter().zip(&wt).all(|(a, b)| a.to_lowercase() == *b);
        if starts {
            let gate = head_tokens[wt.len()];
            if !is_token(gate) {
                return None;
            }
            let mut a = act(ActKind::Signoff, reason);
            a.gate = Some(gate.to_string());
            return Some(a);
        }
    }
    let tokens: Vec<&str> = p.split_whitespace().collect();
    match tokens.first().map(|t| t.to_ascii_lowercase()).as_deref() {
        Some("allow-protected") => allow_protected(&tokens[1..]),
        Some("attest-private") if tokens.len() == 1 => Some(act(ActKind::AttestPrivate, None)),
        _ => None,
    }
}

fn act(kind: ActKind, reason: Option<String>) -> OwnerAct {
    let mut a = OwnerAct::default();
    a.act = kind;
    a.reason = reason;
    a
}

/// `Q<n>: <text>`.
fn answer(p: &str) -> Option<OwnerAct> {
    let rest = p.strip_prefix(['Q', 'q'])?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() {
        return None;
    }
    let text = rest[digits.len()..]
        .trim_start_matches([' ', '\t'])
        .strip_prefix(':')?
        .trim();
    if text.is_empty() {
        return None;
    }
    let n: u32 = digits.parse().ok()?;
    let mut a = act(ActKind::Answer, None);
    a.question = Some(n);
    a.answer = Some(text.to_string());
    Some(a)
}

/// `/caster:<command> [args]`.
fn slash(rest: &str) -> Option<OwnerAct> {
    let (cmd, args) = match rest.split_once(char::is_whitespace) {
        Some((c, a)) => (c, a.trim()),
        None => (rest, ""),
    };
    let reason = (!args.is_empty()).then(|| args.to_string());
    match cmd {
        "hold" => Some(act(ActKind::Hold, reason)),
        "go" => Some(act(ActKind::Go, reason)),
        "signoff" => {
            let (gate, why) = match args.split_once(char::is_whitespace) {
                Some((g, w)) => (g, Some(w.trim().to_string()).filter(|w| !w.is_empty())),
                None => (args, None),
            };
            if !is_token(gate) {
                return None;
            }
            let mut a = act(ActKind::Signoff, why);
            a.gate = Some(gate.to_string());
            Some(a)
        }
        _ => None,
    }
}

/// `allow-protected <ID> [--path <glob>]...`.
fn allow_protected(args: &[&str]) -> Option<OwnerAct> {
    let (id, mut rest) = args.split_first()?;
    if !is_token(id) {
        return None;
    }
    let mut paths = Vec::new();
    while let Some((flag, tail)) = rest.split_first() {
        let glob = match flag.strip_prefix("--path=") {
            Some(g) => {
                rest = tail;
                g
            }
            None if *flag == "--path" => {
                let (g, tail) = tail.split_first()?;
                rest = tail;
                *g
            }
            None => return None,
        };
        if glob.is_empty() {
            return None;
        }
        paths.push(glob.to_string());
    }
    let mut a = act(ActKind::AllowProtected, None);
    a.id = Some((*id).to_string());
    a.paths = paths;
    Some(a)
}

/// The prompt's head and its reason: after `--reason `, inside final parentheses, after the first `:`, or after
/// ` - ` or ` — `.
fn split_reason(p: &str) -> (&str, Option<String>) {
    let some = |r: &str| Some(r.trim().to_string()).filter(|r| !r.is_empty());
    if let Some((h, r)) = p.split_once(" --reason ") {
        return (h, some(r.trim_matches(['"', '\''])));
    }
    if p.ends_with(')')
        && let Some(open) = p.rfind(" (")
    {
        return (&p[..open], some(&p[open + 2..p.len() - 1]));
    }
    if let Some((h, r)) = p.split_once(':') {
        return (h, some(r));
    }
    for sep in [" - ", " — ", " – "] {
        if let Some((h, r)) = p.split_once(sep) {
            return (h, some(r));
        }
    }
    (p, None)
}

/// Lower case, single spaces, without a final `.` or `!`.
fn norm(s: &str) -> String {
    let s = s.trim().trim_end_matches(['.', '!']).trim();
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

fn norm_words<'a>(words: impl Iterator<Item = &'a String>) -> Vec<String> {
    words.map(|w| norm(w)).filter(|w| !w.is_empty()).collect()
}

/// One token of name characters: a gate or a slice ID.
fn is_token(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '*'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::locale::preset;
    use caster_contracts::ledger::{Provenance, Source, TtyProvenance};
    use chrono::{DateTime, Duration, Utc};

    fn t(min: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000, 0).unwrap() + Duration::minutes(min)
    }

    fn line(min: i64, mut a: OwnerAct, with_provenance: bool) -> LedgerLine {
        if with_provenance {
            let mut p = TtyProvenance::default();
            p.user = "owner".into();
            a.provenance = Some(Provenance::Tty(p));
        }
        LedgerLine::new(t(min), Source::default(), Event::OwnerAct(a))
    }

    fn m(prompt: &str) -> Option<OwnerAct> {
        match_owner_act(prompt, &preset("en"), &OwnerSection::default())
    }

    #[test]
    fn hold_and_go_replay_in_order() {
        let ev = vec![
            line(0, act(ActKind::Hold, Some("ci red".into())), true),
            line(5, act(ActKind::Hold, Some("still red".into())), true),
        ];
        let h = hold_state(&ev);
        assert!(h.active);
        assert_eq!(h.since, Some(t(0)), "a second hold keeps the start");
        assert_eq!(h.reason.as_deref(), Some("still red"));
        let mut ev2 = ev.clone();
        ev2.push(line(9, act(ActKind::Go, None), true));
        assert_eq!(hold_state(&ev2), HoldState::default());
        let forged = vec![line(0, act(ActKind::Hold, None), false)];
        assert!(!hold_state(&forged).active, "an act without provenance is ignored");
        let mut late_go_forged = ev.clone();
        late_go_forged.push(line(9, act(ActKind::Go, None), false));
        assert!(hold_state(&late_go_forged).active);
    }

    #[test]
    fn signoff_needs_the_gate_and_a_provenance() {
        let mut a = act(ActKind::Signoff, None);
        a.gate = Some("release-1".into());
        assert!(signed_off(&[line(0, a.clone(), true)], "release-1"));
        assert!(!signed_off(&[line(0, a.clone(), true)], "release-2"));
        assert!(!signed_off(&[line(0, a, false)], "release-1"));
        assert!(!signed_off(&[], ""));
    }

    #[test]
    fn allowed_protected_covers_slice_and_paths() {
        let mut a = act(ActKind::AllowProtected, None);
        a.id = Some("G1-S2".into());
        a.paths = vec!["caster.toml".into(), ".github/workflows/**".into()];
        let ev = vec![line(0, a.clone(), true)];
        let p = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(allowed_protected(&ev, "G1-S2", &p(&["caster.toml"])));
        assert!(allowed_protected(
            &ev,
            "G1-S2",
            &p(&[".github/workflows/ci.yml", "./caster.toml"])
        ));
        assert!(allowed_protected(&ev, "G1-S2", &p(&[".github\\workflows\\ci.yml"])));
        assert!(
            !allowed_protected(&ev, "G1-S2", &p(&["caster.toml", "AGENTS.md"])),
            "AGENTS.md is not covered"
        );
        assert!(!allowed_protected(&ev, "G1-S3", &p(&["caster.toml"])), "another slice");
        assert!(!allowed_protected(
            &[line(0, a.clone(), false)],
            "G1-S2",
            &p(&["caster.toml"])
        ));
        let mut all = act(ActKind::AllowProtected, None);
        all.id = Some("G1-S3".into());
        let ev = vec![line(0, all, true)];
        assert!(allowed_protected(
            &ev,
            "G1-S3",
            &p(&["AGENTS.md", ".caster/hooks/pre-commit"])
        ));
        assert!(!allowed_protected(&[], "G1-S3", &[]));
        let mut star = act(ActKind::AllowProtected, None);
        star.id = Some("G1-S4".into());
        star.paths = vec!["docs/process/*".into()];
        let ev = vec![line(0, star, true)];
        assert!(allowed_protected(&ev, "G1-S4", &p(&["docs/process/STATUS.md"])));
        assert!(
            !allowed_protected(&ev, "G1-S4", &p(&["docs/process/reviews/a.md"])),
            "* stays in one dir"
        );
    }

    #[test]
    fn attestation_is_for_the_exact_url() {
        let mut a = act(ActKind::AttestPrivate, None);
        a.remote_url = Some("git@example.com:team/repo.git".into());
        let ev = vec![line(0, a.clone(), true)];
        assert!(attested_private(&ev, "git@example.com:team/repo.git"));
        assert!(!attested_private(&ev, "git@example.com:team/other.git"));
        assert!(!attested_private(&[line(0, a, false)], "git@example.com:team/repo.git"));
        assert!(!attested_private(&ev, ""));
    }

    #[test]
    fn go_and_hold_words_match_exactly() {
        assert_eq!(m("go").unwrap().act, ActKind::Go);
        assert_eq!(m("  Go!  ").unwrap().act, ActKind::Go);
        let h = m("hold: waiting for the review").unwrap();
        assert_eq!(h.act, ActKind::Hold);
        assert_eq!(h.reason.as_deref(), Some("waiting for the review"));
        assert_eq!(m("pause (lunch)").unwrap().reason.as_deref(), Some("lunch"));
        assert_eq!(m("hold - quota").unwrap().reason.as_deref(), Some("quota"));
        assert_eq!(m("hold --reason \"ci red\"").unwrap().reason.as_deref(), Some("ci red"));
        assert_eq!(m("hold:").unwrap().reason, None);
        for not in [
            "go ahead and push",
            "let's go",
            "hold on, what does X do?",
            "go\nnow",
            "gopher",
            "",
        ] {
            assert_eq!(m(not), None, "{not:?}");
        }
        let mut extra = OwnerSection::default();
        extra.go_words = vec!["Ship It".into()];
        extra.hold_words = vec!["wait".into()];
        let en = preset("en");
        assert_eq!(match_owner_act("ship it.", &en, &extra).unwrap().act, ActKind::Go);
        assert_eq!(match_owner_act("wait: lunch", &en, &extra).unwrap().act, ActKind::Hold);
        let pt = preset("pt-BR");
        assert_eq!(
            match_owner_act("continua", &pt, &OwnerSection::default()).unwrap().act,
            ActKind::Go
        );
        assert_eq!(
            match_owner_act("pausa", &pt, &OwnerSection::default()).unwrap().act,
            ActKind::Hold
        );
    }

    #[test]
    fn signoff_allow_protected_attest_and_slash_forms() {
        let s = m("signoff release-1").unwrap();
        assert_eq!((s.act, s.gate.as_deref()), (ActKind::Signoff, Some("release-1")));
        let s = m("Sign off Release-2: all green").unwrap();
        assert_eq!(s.gate.as_deref(), Some("Release-2"), "the gate keeps its case");
        assert_eq!(s.reason.as_deref(), Some("all green"));
        assert_eq!(m("signoff"), None);
        assert_eq!(m("signoff the whole thing"), None);
        let a = m("allow-protected G1-S2").unwrap();
        assert_eq!(
            (a.act, a.id.as_deref(), a.paths.len()),
            (ActKind::AllowProtected, Some("G1-S2"), 0)
        );
        let a = m("allow-protected G1-S2 --path caster.toml --path=.github/**").unwrap();
        assert_eq!(a.paths, vec!["caster.toml".to_string(), ".github/**".to_string()]);
        assert_eq!(m("allow-protected G1-S2 because I said so"), None);
        assert_eq!(m("allow-protected"), None);
        assert_eq!(m("attest-private").unwrap().act, ActKind::AttestPrivate);
        assert_eq!(m("attest-private origin please"), None);
        assert_eq!(m("/caster:hold quota").unwrap().reason.as_deref(), Some("quota"));
        assert_eq!(m("/caster:go").unwrap().act, ActKind::Go);
        let s = m("/caster:signoff release-1 looks right").unwrap();
        assert_eq!(
            (s.gate.as_deref(), s.reason.as_deref()),
            (Some("release-1"), Some("looks right"))
        );
        assert_eq!(m("/caster:status"), None);
    }

    #[test]
    fn a_bare_caster_orchestrate_prompt_is_no_owner_act() {
        assert_eq!(m("/caster:orchestrate"), None);
        assert_eq!(m("/caster:orchestrate 1a2b3c"), None);
    }

    #[test]
    fn answers_take_the_rest_of_the_prompt() {
        let a = m("Q3: b").unwrap();
        assert_eq!(
            (a.act, a.question, a.answer.as_deref()),
            (ActKind::Answer, Some(3), Some("b"))
        );
        let a = m("q12 : keep the cache\nand drop the queue").unwrap();
        assert_eq!(a.question, Some(12));
        assert_eq!(a.answer.as_deref(), Some("keep the cache\nand drop the queue"));
        assert_eq!(m("Q3:"), None);
        assert_eq!(m("Q: b"), None);
        assert_eq!(m("Question 3: b"), None);
    }

    fn request(id: &str) -> OwnerAct {
        let mut a = act(ActKind::Request, None);
        a.request = Some(id.into());
        a.to = vec![HEAD.into()];
        a.text = Some("plan the next milestone".into());
        a
    }

    fn cancel(id: &str) -> OwnerAct {
        let mut a = act(ActKind::Cancel, None);
        a.request = Some(id.into());
        a
    }

    #[test]
    fn request_ids_parse_in_any_written_form() {
        for (id, n) in [
            ("R12", 12),
            ("r12", 12),
            ("R012", 12),
            (" R1 ", 1),
            ("R4294967295", u32::MAX),
        ] {
            assert_eq!(request_number(id), Some(n), "{id}");
        }
        for bad in ["R0", "R", "12", "Q12", "R-1", "R1a", "R 1", "R4294967296", "RR1", "R+1"] {
            assert_eq!(request_number(bad), None, "{bad}");
        }
        assert_eq!(request_id(7), "R7");
    }

    #[test]
    fn request_ids_count_from_the_ledger_and_cancels_close_them() {
        assert_eq!(next_request_id(&[]).as_deref(), Some("R1"));
        assert_eq!(
            next_request_id(&[line(0, request("R4294967295"), false)]),
            None,
            "never given twice"
        );
        // A line without a provenance is no request, but its ID is still never given again.
        let ev = vec![
            line(0, request("R1"), true),
            line(1, request("r3"), false),
            line(2, request("R2"), true),
            line(3, cancel("R2"), true),
            line(4, cancel("R1"), false),
        ];
        assert_eq!(next_request_id(&ev).as_deref(), Some("R4"));
        let open: Vec<&str> = open_requests(&ev).iter().filter_map(|a| a.request.as_deref()).collect();
        assert_eq!(open, ["R1"], "R2 is cancelled; R3 and R1's cancel have no provenance");
        assert!(request_act(&ev, "r1").is_some());
        assert!(request_act(&ev, "R3").is_none(), "no provenance, no request");
        assert!(request_act(&ev, "R9").is_none());
    }

    #[test]
    fn request_targets_resolve_ids_names_and_the_head() {
        let mut cfg = ProjectConfig::default();
        // No specialist declared: the Head alone.
        assert_eq!(request_target(&cfg, "Head"), RequestTarget::One(HEAD.into()));
        assert_eq!(request_target(&cfg, "alpha"), RequestTarget::Unknown);
        let named = |name: &str| {
            let mut s = caster_contracts::config::SpecialistSection::default();
            s.name = name.into();
            s
        };
        cfg.specialists.insert(HEAD.into(), named("Lead"));
        cfg.specialists.insert("alpha".into(), named("Ana Maria"));
        cfg.specialists.insert("beta".into(), named(""));
        for (name, id) in [
            ("lead", HEAD),
            ("HEAD", HEAD),
            ("Alpha", "alpha"),
            (" ana  MARIA ", "alpha"),
            ("beta", "beta"),
        ] {
            assert_eq!(request_target(&cfg, name), RequestTarget::One(id.into()), "{name}");
        }
        for unknown in ["", "  ", "ana", "gamma", "Lead specialist"] {
            assert_eq!(request_target(&cfg, unknown), RequestTarget::Unknown, "{unknown:?}");
        }
        // An ID wins over a display name; two equal display names are ambiguous.
        cfg.specialists.insert("gamma".into(), named("beta"));
        assert_eq!(request_target(&cfg, "beta"), RequestTarget::One("beta".into()));
        cfg.specialists.insert("delta".into(), named("lead"));
        assert_eq!(
            request_target(&cfg, "LEAD"),
            RequestTarget::Ambiguous(vec!["delta".into(), HEAD.into()])
        );
    }
}
