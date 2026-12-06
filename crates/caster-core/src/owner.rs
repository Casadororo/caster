//! Owner state from the ledger, and owner-act recognition in prompts (architecture §10.5).
//!
//! Every reader here ignores an `owner.act` line without a provenance: such a line is not an owner act (§6.5).
//! [`match_owner_act`] only recognises the act a prompt is; whether the prompt may make one (no agent marker, no
//! print or SDK entrypoint, no relay marker) is the UserPromptSubmit handler's check, and the provenance is its
//! to fill.

use crate::config::CharterScope;
use caster_contracts::ErrorCode;
use caster_contracts::config::{OwnerSection, ProjectConfig};
use caster_contracts::engine::EnginePlan;
use caster_contracts::ledger::{ActKind, Event, LedgerLine, MergeRefused, OwnerAct, Provenance};
use caster_contracts::locale::Locale;
use caster_contracts::proof::Receipt;
use caster_contracts::state::{HeldSpecialist, HoldState};
use chrono::{DateTime, Utc};

/// The owner acts of `events` that carry a provenance, in ledger order, with their lines.
fn acts(events: &[LedgerLine]) -> impl Iterator<Item = (&LedgerLine, &OwnerAct)> {
    events.iter().filter_map(|l| match &l.event {
        Event::OwnerAct(a) if a.provenance.is_some() => Some((l, a)),
        _ => None,
    })
}

/// Whether an owner act moves the hold on all work: a `hold` that names no specialist, and a `go` that names neither
/// a request nor a specialist. A go that names a request lets that request's held quote go on (specialists §5.1),
/// and a hold or go that names a specialist holds or lets go that specialist alone ([`one_specialist`], R-SPEC-05):
/// both leave the hold as it is. Every reader of the hold decides by this one test.
pub fn moves_the_hold(a: &OwnerAct) -> bool {
    match a.act {
        ActKind::Hold => one_specialist(a).is_none(),
        ActKind::Go => a.request.is_none() && one_specialist(a).is_none(),
        _ => false,
    }
}

/// The specialist a `hold` or `go` act holds or lets go alone (`OwnerAct.specialist`, not blank), by ID; `None` for
/// any other act, and for a hold or go of all work.
pub fn one_specialist(a: &OwnerAct) -> Option<&str> {
    if !matches!(a.act, ActKind::Hold | ActKind::Go) {
        return None;
    }
    a.specialist.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

/// The specialists the owner holds now (R-SPEC-05), by ID in ID order: the owner's `hold` and `go` acts that name
/// one specialist ([`one_specialist`]), replayed in ledger order. A hold of a held specialist keeps its start and
/// takes the newer reason, when it gives one; a go that names it lifts it. The hold on all work neither adds to nor
/// lifts these, and these never move it. The IDs are as recorded: whether the config still declares one is the
/// reader's to check.
pub fn held_specialists(events: &[LedgerLine]) -> Vec<HeldSpecialist> {
    let mut held: std::collections::BTreeMap<String, HeldSpecialist> = std::collections::BTreeMap::new();
    for (line, act) in acts(events) {
        let Some(id) = one_specialist(act) else {
            continue;
        };
        match act.act {
            ActKind::Hold => {
                let h = held.entry(id.to_string()).or_insert_with(|| {
                    let mut h = HeldSpecialist::default();
                    h.specialist = id.to_string();
                    h.since = Some(line.ts);
                    h
                });
                if let Some(r) = act.reason.as_deref().map(str::trim).filter(|r| !r.is_empty()) {
                    h.reason = Some(r.to_string());
                }
            }
            ActKind::Go => {
                held.remove(id);
            }
            _ => {}
        }
    }
    held.into_values().collect()
}

/// The hold after replaying the owner's hold and go acts in ledger order ([`moves_the_hold`]). A hold while one is
/// active keeps its start and takes the newer reason, when it gives one. The specialists the owner holds one by one
/// are [`held_specialists`].
pub fn hold_state(events: &[LedgerLine]) -> HoldState {
    let mut h = HoldState::default();
    for (line, act) in acts(events).filter(|(_, a)| moves_the_hold(a)) {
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
/// separated) of the commit `sha`, the lane head the merge judges. With no act for the slice, nothing is covered.
///
/// A path `scope` holds (a specialist's directory or an instrument path, docs/design/specialists.md §9.3) is
/// covered only by an act whose `sha` is that of the slice's latest protected `merge.refused`, when that refusal's
/// commit is `sha`, and only through the act's paths: an act without paths covers none of them. So an Allow binds to
/// the commit the owner saw refused; a lane that moves after it, a fix included, needs a new refusal and a new Allow.
///
/// Every other protected path keeps 0.2's meaning, whatever an act's `sha` says: an act without paths covers every
/// one of them, and an act's paths are globs in which `*` stays inside one directory and `**` crosses them.
pub fn allowed_protected(events: &[LedgerLine], id: &str, paths: &[String], scope: &CharterScope, sha: &str) -> bool {
    let id = id.trim();
    let mine: Vec<&OwnerAct> = acts(events)
        .filter(|(_, a)| a.act == ActKind::AllowProtected && a.id.as_deref().map(str::trim) == Some(id))
        .map(|(_, a)| a)
        .collect();
    if id.is_empty() || mine.is_empty() {
        return false;
    }
    let (bound, ordinary): (Vec<&String>, Vec<&String>) = paths.iter().partition(|p| scope.holds(p));
    let every = mine.iter().any(|a| a.paths.iter().all(|p| p.trim().is_empty()));
    if !every && !covered(&mine, &ordinary, false) {
        return false;
    }
    if bound.is_empty() {
        return true;
    }
    let sha = sha.trim();
    let Some(refused) = latest_refusal(events, id)
        .map(|(_, r)| r.sha.trim())
        .filter(|r| same_sha(r, sha))
    else {
        return false;
    };
    let at_refusal: Vec<&OwnerAct> = mine
        .into_iter()
        .filter(|a| a.sha.as_deref().is_some_and(|s| same_sha(s.trim(), refused)))
        .collect();
    covered(&at_refusal, &bound, true)
}

/// The loosenings (`<item>.<field>=<value>`, docs/design/specialists.md §6.5, R-PROOF-01) of the Allow that lifts
/// slice `id`'s protected refusal of the commit `sha`, the lane head the merge judges: those of the slice's
/// `allow_protected` acts with a provenance whose `sha` is that of the slice's latest `PROTECTED_PATH_TOUCHED`
/// refusal, when that refusal's commit is `sha`, the acts [`allowed_protected`] binds. An act bound to an older
/// refusal, to another commit or to none gives none, so a loosening never outlives the commit the owner saw refused
/// and never lifts a later weakening. Trimmed, in ledger order, and only those [`loosen_well_formed`] accepts; the
/// merge's ratchet reads them.
pub fn bound_loosen(events: &[LedgerLine], id: &str, sha: &str) -> Vec<String> {
    let (id, sha) = (id.trim(), sha.trim());
    if id.is_empty() {
        return Vec::new();
    }
    let Some(refused) = latest_refusal(events, id)
        .map(|(_, r)| r.sha.trim())
        .filter(|r| same_sha(r, sha))
    else {
        return Vec::new();
    };
    acts(events)
        .filter(|(_, a)| a.act == ActKind::AllowProtected && a.id.as_deref().map(str::trim) == Some(id))
        .filter(|(_, a)| a.sha.as_deref().is_some_and(|s| same_sha(s.trim(), refused)))
        .flat_map(|(_, a)| a.loosen.iter())
        .map(|l| l.trim().to_string())
        .filter(|l| loosen_well_formed(l))
        .collect()
}

/// Whether the owner's accept lets the items slice `id`'s plan entry rebaselines merge at the commit `sha`, the lane
/// head the merge judges, with `receipt` the receipt that stands for it (docs/design/specialists.md §6.5): the
/// slice's latest `REBASELINE_PENDING` refusal names `sha` and was recorded after the receipt's `proof.ran` line
/// ([`rebaseline_refusal`]), and an `accept` act of the slice with a provenance whose `sha` is that refusal's
/// follows it. So an accept binds to the commit the owner saw refused and to the candidates that receipt kept, in
/// ledger order `proof.ran`, refusal, accept: a lane that moves needs a new refusal and a new accept, and so does a
/// proof job that runs again for the same commit (its candidates are new), even when the owner answers the older
/// refusal after it ran.
///
/// `events` are the ledger's `owner.act`, `merge.refused` and `proof.ran` lines in ledger order; without the
/// receipt's line among them nothing is accepted.
pub fn accepted_rebaseline(events: &[LedgerLine], id: &str, sha: &str, receipt: &Receipt) -> bool {
    let (id, sha) = (id.trim(), sha.trim());
    if id.is_empty() {
        return false;
    }
    let Some((at, refused)) = refused_since(events, id, receipt)
        .map(|(n, r)| (n, r.sha.trim()))
        .filter(|(_, r)| same_sha(r, sha))
    else {
        return false;
    };
    events[at + 1..].iter().any(|l| match &l.event {
        Event::OwnerAct(a) => {
            a.provenance.is_some()
                && a.act == ActKind::Accept
                && a.id.as_deref().map(str::trim) == Some(id)
                && a.sha.as_deref().is_some_and(|s| same_sha(s.trim(), refused))
        }
        _ => false,
    })
}

/// The slice's open `REBASELINE_PENDING` refusal that answers `receipt`, the one the owner's accept binds for it:
/// the slice's latest such `merge.refused`, when recorded after the receipt's `proof.ran` line and while no `merged`
/// line of the slice follows it. None while the merge has not refused the candidates of that receipt yet (a proof job
/// ran again since the latest refusal), or when the receipt's line is not among `events`.
pub fn rebaseline_refusal<'a>(events: &'a [LedgerLine], id: &str, receipt: &Receipt) -> Option<&'a MergeRefused> {
    let id = id.trim();
    refused_since(events, id, receipt)
        .filter(|(n, _)| {
            !events[n + 1..]
                .iter()
                .any(|l| matches!(&l.event, Event::Merged(m) if m.id.trim() == id))
        })
        .map(|(_, r)| r)
}

/// The slice's latest `REBASELINE_PENDING` `merge.refused`, with its index in `events`, when it follows the last
/// `proof.ran` line of `receipt`.
fn refused_since<'a>(events: &'a [LedgerLine], id: &str, receipt: &Receipt) -> Option<(usize, &'a MergeRefused)> {
    let measured = events
        .iter()
        .rposition(|l| matches!(&l.event, Event::ProofRan(r) if r == receipt))?;
    latest_refusal_of(events, id, ErrorCode::RebaselinePending).filter(|(n, _)| *n > measured)
}

/// Whether the paths of `acts` (globs, `*` inside one directory, `**` across them) cover every one of `paths`. With
/// `exact`, an act's path equal to a path also covers it, so a file name holding a glob character (`[`, `{`), which
/// the refusal prints as it is, is allowed by that name; 0.2's ordinary paths keep globs alone.
fn covered(acts: &[&OwnerAct], paths: &[&String], exact: bool) -> bool {
    let named: Vec<String> = acts
        .iter()
        .flat_map(|a| a.paths.iter())
        .map(|p| normalise_path(p))
        .collect();
    let globs: Vec<globset::GlobMatcher> = acts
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
        (exact && named.contains(&p)) || globs.iter().any(|g| g.is_match(&p))
    })
}

/// Two full commit names, in any case. An empty one names nothing.
fn same_sha(a: &str, b: &str) -> bool {
    !a.is_empty() && a.eq_ignore_ascii_case(b)
}

/// The slice's latest `merge.refused` for protected paths, the refusal an Allow answers, with its index in
/// `events`.
fn latest_refusal<'a>(events: &'a [LedgerLine], id: &str) -> Option<(usize, &'a MergeRefused)> {
    latest_refusal_of(events, id, ErrorCode::ProtectedPathTouched)
}

/// The slice's latest `merge.refused` with `code`, with its index in `events`.
fn latest_refusal_of<'a>(events: &'a [LedgerLine], id: &str, code: ErrorCode) -> Option<(usize, &'a MergeRefused)> {
    let code = format!("{code:?}");
    events.iter().enumerate().rev().find_map(|(n, l)| match &l.event {
        Event::MergeRefused(r) if r.id.trim() == id && r.code.trim() == code => Some((n, r)),
        _ => None,
    })
}

/// The slice's open protected refusal, the one an Allow answers and `owner state` shows: its latest
/// `PROTECTED_PATH_TOUCHED` `merge.refused`, while no `merged` line of the slice follows it.
pub fn open_refusal<'a>(events: &'a [LedgerLine], id: &str) -> Option<&'a MergeRefused> {
    open_refusal_of(events, id, ErrorCode::ProtectedPathTouched)
}

/// The slice's open refusal with `code`: its latest `merge.refused` with that code, while no `merged` line of the
/// slice follows it. An Allow answers the `PROTECTED_PATH_TOUCHED` one ([`open_refusal`]), an accept the
/// `REBASELINE_PENDING` one.
pub fn open_refusal_of<'a>(events: &'a [LedgerLine], id: &str, code: ErrorCode) -> Option<&'a MergeRefused> {
    let id = id.trim();
    latest_refusal_of(events, id, code)
        .filter(|(n, _)| {
            !events[n + 1..]
                .iter()
                .any(|l| matches!(&l.event, Event::Merged(m) if m.id.trim() == id))
        })
        .map(|(_, r)| r)
}

/// The fewest hex digits of a commit an Allow may name: the sha8 a refusal prints.
pub const SHA_PREFIX_MIN: usize = 8;

/// Whether full commit name `full` begins with `given`, in any case.
fn begins(full: &str, given: &str) -> bool {
    full.get(..given.len()).is_some_and(|p| p.eq_ignore_ascii_case(given))
}

/// The refused commit an Allow for slice `id` binds to (docs/design/specialists.md §9.3), in full and lower case,
/// from `given`, [`SHA_PREFIX_MIN`] to 64 hex digits in any case: the `sha` of the slice's [`open_refusal`], when
/// `given` begins it. Only that refusal's commit can bind (an older refusal's commit is no longer the lane's work).
/// `given` must also begin no other commit a `merge.refused` names, of any slice: a lane can make a commit whose
/// first digits are those of a commit the owner saw refused, and the owner would then bind the newer one unseen. The
/// reason, naming the commit that would bind, otherwise.
pub fn refused_commit(events: &[LedgerLine], id: &str, given: &str) -> Result<String, String> {
    refused_commit_of(events, id, given, ErrorCode::ProtectedPathTouched)
}

/// The refused commit an act answering slice `id`'s open refusal with `code` binds to, by the rules of
/// [`refused_commit`]: an Allow's (`PROTECTED_PATH_TOUCHED`) and an accept's (`REBASELINE_PENDING`, specialists
/// §6.5). The digits must begin the commit of that open refusal and no other commit any `merge.refused` names, of
/// any slice and any code.
pub fn refused_commit_of(events: &[LedgerLine], id: &str, given: &str, code: ErrorCode) -> Result<String, String> {
    let what = match code {
        ErrorCode::RebaselinePending => "rebaseline",
        _ => "protected",
    };
    let (id, given) = (id.trim(), given.trim());
    if given.len() < SHA_PREFIX_MIN || given.len() > 64 || !given.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "`{}` is not a commit: give at least the first {SHA_PREFIX_MIN} hex digits of the refused commit",
            given.chars().filter(|c| !c.is_control()).take(40).collect::<String>()
        ));
    }
    let Some(r) = open_refusal_of(events, id, code).filter(|r| !r.sha.trim().is_empty()) else {
        return Err(format!("{id} has no open {what} refusal that names a commit"));
    };
    let full = r.sha.trim();
    if !begins(full, given) {
        return Err(format!(
            "{given} is not the commit of {id}'s latest {what} refusal, which is {}",
            full.get(..SHA_PREFIX_MIN).unwrap_or(full)
        ));
    }
    let mut others: Vec<String> = events
        .iter()
        .filter_map(|l| match &l.event {
            Event::MergeRefused(o) => Some(o.sha.trim()),
            _ => None,
        })
        .filter(|s| begins(s, given) && !s.eq_ignore_ascii_case(full))
        .map(str::to_ascii_lowercase)
        .collect();
    others.sort();
    others.dedup();
    if !others.is_empty() {
        return Err(format!(
            "{given} begins more than one refused commit: {} ({id}'s latest {what} refusal) and {}; check which \
             one you looked at, and give that one in full",
            full.to_ascii_lowercase(),
            others.join(" and ")
        ));
    }
    Ok(full.to_ascii_lowercase())
}

/// Why the parts of an Allow make no act ([`allow_shape`]), for each surface to word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AllowFault {
    /// This loosening is not `<item>.<field>=<value>`.
    Loosen(String),
    /// The refused commit was given blank.
    BlankSha,
    /// A loosening without the refused commit.
    LoosenWithoutSha,
    /// A refused commit without paths.
    ShaWithoutPaths,
}

/// The checks an Allow's parts pass before its commit is resolved ([`refused_commit`]), the same for the terminal's
/// `allow-protected` and the typed prompt (docs/design/specialists.md §9.3), in this order: every loosening is well
/// formed ([`loosen_well_formed`]); a commit given is not blank (an empty shell variable is no 0.2 act); a loosening
/// comes with the commit (it names one commit's exam change); and a commit comes with paths (a bound act covers a
/// specialist's directory and the instruments only through its paths). `paths` and `loosen` are trimmed, without
/// blanks.
pub fn allow_shape(sha: Option<&str>, paths: &[String], loosen: &[String]) -> Result<(), AllowFault> {
    if let Some(bad) = loosen.iter().find(|l| !loosen_well_formed(l)) {
        return Err(AllowFault::Loosen(bad.clone()));
    }
    let sha = sha.map(str::trim);
    if sha == Some("") {
        return Err(AllowFault::BlankSha);
    }
    if !loosen.is_empty() && sha.is_none() {
        return Err(AllowFault::LoosenWithoutSha);
    }
    if sha.is_some() && paths.is_empty() {
        return Err(AllowFault::ShaWithoutPaths);
    }
    Ok(())
}

/// The owner acts that approve what lane-built code made (docs/design/specialists.md §7.9): one from a typed prompt
/// or the app waits while a proof job runs, since lane-built code runs then and can synthesize input into the
/// owner's windows: the Allow, and the accept of candidate goldens (specialists §6.5).
pub const APPROVAL_ACTS: &[ActKind] = &[ActKind::AllowProtected, ActKind::Accept];

/// Whether an act of `kind` recorded from `from` waits for a running proof job: an approval act ([`APPROVAL_ACTS`])
/// from anywhere but the terminal. The terminal's op runs only with a terminal on stdin and stdout and no agent
/// marker, and stays the owner's way through while a job runs; a typed prompt, the app and any later surface wait.
pub fn waits_for_proof(kind: ActKind, from: &Provenance) -> bool {
    APPROVAL_ACTS.contains(&kind) && !matches!(from, Provenance::Tty(_))
}

/// The wait in the owner's words: `espera a prova terminar, ~4 min` in pt-BR (and `legacy`), `wait for the proof to
/// finish, ~4 min` otherwise; without the minutes when the job's length is unknown.
pub fn proof_wait(loc: &Locale, eta_min: Option<u32>) -> String {
    let words = match loc.tag.as_str() {
        "pt-BR" | "legacy" => "espera a prova terminar",
        _ => "wait for the proof to finish",
    };
    match eta_min {
        Some(m) => format!("{words}, ~{m} min"),
        None => words.to_string(),
    }
}

/// An approval act's name in a reply and its terminal form, which does not wait for a proof job: the one table the
/// hook, the app and the owner ops word a refusal by. An act [`APPROVAL_ACTS`] gains before it gets its words here
/// reads as an owner act.
pub fn approval_words(kind: ActKind) -> (&'static str, &'static str) {
    match kind {
        ActKind::AllowProtected => ("allow-protected", "caster allow-protected"),
        ActKind::Accept => ("accept", "caster baseline accept"),
        _ => ("Owner act", "caster"),
    }
}

/// Why an approval act of `kind` waits ([`waits_for_proof`]), the same from the hook, the app and the owner ops: the
/// job, the reason, the wait in the owner's words ([`proof_wait`]) and the act's terminal form ([`approval_words`]),
/// which does not wait. It names no step or slice: a record lane code can write never reaches the owner's session.
pub fn proof_wait_reason(kind: ActKind, loc: &Locale, eta_min: Option<u32>) -> String {
    let terminal = approval_words(kind).1;
    format!(
        "a proof job is running, and lane-built code can type into your windows while it runs, so an approval from \
         a prompt or the app waits for it: {} (`caster engine status` shows the job). `{terminal}` in a terminal \
         does not wait",
        proof_wait(loc, eta_min)
    )
}

/// The owner card of the proof jobs that wait for the machine by day (specialists §8): who needs it, for about how
/// long, and how to let them run now or when they run otherwise. `names` are the specialists whose items take the
/// lease (their IDs in `next`, which agents read; the app shows display names), `minutes` the jobs' expected length,
/// `display` whether a job takes the display rather than only quiet, and `night` the night window as written, or
/// `None` when `[proof] night` sets none that reads. In pt-BR (and `legacy`): `alpha precisa da tela por ~6 min.
/// Liberar agora? ...`; otherwise `alpha needs the screen for ~6 min. Release it now? ...`. It ends with no period.
pub fn machine_card(loc: &Locale, names: &[String], minutes: u32, display: bool, night: Option<&str>) -> String {
    let pt = matches!(loc.tag.as_str(), "pt-BR" | "legacy");
    let and = if pt { " e " } else { " and " };
    let who = match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{}{and}{last}", rest.join(", ")),
    };
    let many = names.len() > 1;
    if pt {
        let needs = match (many, display) {
            (false, true) => "precisa da tela",
            (true, true) => "precisam da tela",
            (false, false) => "precisa da máquina parada",
            (true, false) => "precisam da máquina parada",
        };
        let otherwise = match night {
            Some(w) => format!("senão espera a janela da noite, {w}"),
            None => "senão espera: `[proof] night` não define janela".to_string(),
        };
        format!(
            "{who} {needs} por ~{minutes} min. Liberar agora? `caster machine` (ou `libera a máquina`) libera; \
             {otherwise}"
        )
    } else {
        let needs = match (many, display) {
            (false, true) => "needs the screen",
            (true, true) => "need the screen",
            (false, false) => "needs the machine idle",
            (true, false) => "need the machine idle",
        };
        let otherwise = match night {
            Some(w) => format!("else it waits for the night window, {w}"),
            None => "else it waits: `[proof] night` sets no window".to_string(),
        };
        format!(
            "{who} {needs} for ~{minutes} min. Release it now? `caster machine` (or `machine`) lets it run; \
             {otherwise}"
        )
    }
}

/// Whether `s` has the shape of a loosening an Allow may record (docs/design/specialists.md §6.5):
/// `<item>.<field>=<value>`, the key two or more dot-separated names of ASCII letters, digits, `_` and `-` (an item
/// ID holds dots of its own, so the field is the key's last name), and a value of one line, at most 200 characters,
/// not blank. Nothing checks the item against an exam: the exam lint and the ratchet come later.
pub fn loosen_well_formed(s: &str) -> bool {
    let Some((key, value)) = s.split_once('=') else {
        return false;
    };
    let names: Vec<&str> = key.split('.').collect();
    names.len() >= 2
        && names
            .iter()
            .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
        && !value.trim().is_empty()
        && value.chars().count() <= 200
        && !value.chars().any(char::is_control)
}

/// Whether an owner act opened the charter slice `id` for `specialist` (docs/design/specialists.md §9.3, R-SPEC-01): a
/// `charter.opened {id, specialist, act}` record for exactly that slice and specialist, and the owner act it names,
/// with a provenance, whose line's `ts` is the record's `act`: a `charter` act for the same specialist, or the `hire`
/// act of the same specialist (its preparation slices, §6.1). A hire also opens the Head's charter slices for the
/// instruments and operators its template needs and the Head lacks, so a record of the Head's slice counts with the
/// `hire` act of any specialist too. A record whose act is missing, lacks a provenance, is another kind of act or
/// names another specialist opens nothing, so a ledger line shaped like a record is not enough on its own (`charter
/// open` and the hire write the act and its records together, under one hold of the ops-dir lock). One act may open
/// several slices, each with its own record.
pub fn charter_opened(events: &[LedgerLine], id: &str, specialist: &str) -> bool {
    let (id, specialist) = (id.trim(), specialist.trim());
    if id.is_empty() || specialist.is_empty() {
        return false;
    }
    events.iter().any(|l| {
        let Event::CharterOpened(c) = &l.event else {
            return false;
        };
        let Ok(at) = chrono::DateTime::parse_from_rfc3339(c.act.trim()) else {
            return false;
        };
        c.id.trim() == id
            && c.specialist.trim() == specialist
            && acts(events).any(|(line, a)| line.ts == at && opens_charter_of(a, specialist))
    })
}

/// Whether the owner act `a` is one that opens charter slices of `specialist`: its `charter` act, its `hire` act, or,
/// for the Head, the `hire` act of any specialist (see [`charter_opened`]). A `hire` act counts only with the commit
/// it names, as every hire records one.
fn opens_charter_of(a: &OwnerAct, specialist: &str) -> bool {
    let named = a.specialist.as_deref().map(str::trim).filter(|n| !n.is_empty());
    match a.act {
        ActKind::Charter => named == Some(specialist),
        ActKind::Hire => {
            a.sha.as_deref().is_some_and(|s| !s.trim().is_empty())
                && (named == Some(specialist) || (named.is_some() && specialist == HEAD))
        }
        _ => false,
    }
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
    request_line(events, id).map(|(_, a)| a)
}

/// [`request_act`] with its line.
pub fn request_line<'a>(events: &'a [LedgerLine], id: &str) -> Option<(&'a LedgerLine, &'a OwnerAct)> {
    let n = request_number(id)?;
    acts(events).find(|(_, a)| a.act == ActKind::Request && a.request.as_deref().and_then(request_number) == Some(n))
}

/// Whether a `cancel` act of the owner's (with a provenance) names request `n`, wherever it lies: before intake it
/// withdraws the request, after intake it drops the request's held quote (specialists §5.1). Either way no slice of
/// the request is added to the plan from then on, and a plan that waits for it is dropped.
pub fn request_cancelled(events: &[LedgerLine], n: u32) -> bool {
    acts(events).any(|(_, a)| a.act == ActKind::Cancel && a.request.as_deref().and_then(request_number) == Some(n))
}

/// The ledger kinds that decide which requests are open ([`open_requests`]): the owner acts and the engine's intake
/// outcomes. A reader of the open requests filters the ledger on these.
pub const REQUEST_KINDS: [&str; 3] = ["owner.act", "request.planned", "request.answered"];

/// The number of the request an intake outcome line closes (`request.planned`, `request.answered`, specialists
/// §5.1); `None` for any other line, and for such a line the engine did not write (`src.engine`).
fn outcome_of(l: &LedgerLine) -> Option<u32> {
    if l.src.engine != Some(true) {
        return None;
    }
    match &l.event {
        Event::RequestPlanned(p) => request_number(&p.request),
        Event::RequestAnswered(a) => request_number(&a.request),
        _ => None,
    }
}

/// The open requests, oldest first: `request` acts that no `cancel` act withdrew and no intake outcome of the
/// engine's closed (specialists §5.1 `requests_open`). A request leaves this list for good. `events` must hold the
/// lines of every kind of [`REQUEST_KINDS`].
pub fn open_requests(events: &[LedgerLine]) -> Vec<&OwnerAct> {
    open_request_lines(events).into_iter().map(|(_, a)| a).collect()
}

/// [`open_requests`] with the line of each act.
pub fn open_request_lines(events: &[LedgerLine]) -> Vec<(&LedgerLine, &OwnerAct)> {
    let cancelled: Vec<u32> = acts(events)
        .filter(|(_, a)| a.act == ActKind::Cancel)
        .filter_map(|(_, a)| a.request.as_deref().and_then(request_number))
        .chain(events.iter().filter_map(outcome_of))
        .collect();
    let mut seen: Vec<u32> = Vec::new();
    acts(events)
        .filter(|(_, a)| a.act == ActKind::Request)
        .filter(|(_, a)| match a.request.as_deref().and_then(request_number) {
            Some(n) if !cancelled.contains(&n) && !seen.contains(&n) => {
                seen.push(n);
                true
            }
            _ => false,
        })
        .collect()
}

/// The requests intake may take in at `now` (specialists §5.1 `requests_open`), oldest first: the open requests
/// ([`open_requests`]: no cancel, no intake outcome of the engine's) whose act is at least `grace_s` seconds old
/// (`[owner] request_grace_s`), so a misfire costs one cancel. A request inside its grace is open and waits; so does
/// one whose time lies ahead of `now`. `events` must hold the lines of every kind of [`REQUEST_KINDS`].
pub fn requests_open(events: &[LedgerLine], grace_s: u32, now: DateTime<Utc>) -> Vec<&OwnerAct> {
    let grace = chrono::Duration::seconds(i64::from(grace_s));
    open_request_lines(events)
        .into_iter()
        .filter(|(l, _)| l.ts <= now && now - l.ts >= grace)
        .map(|(_, a)| a)
        .collect()
}

/// The ledger kinds a request's quote reads ([`plan_quote`]): those of [`REQUEST_KINDS`] (the intake outcome and the
/// owner's go), and the slices' first steps and merges, for the estimate.
pub const QUOTE_KINDS: [&str; 6] = [
    "owner.act",
    "request.planned",
    "request.answered",
    "step.started",
    "lane.started",
    "merged",
];

/// The merged slices an estimate reads at most, the newest.
const ETA_WINDOW: usize = 20;
/// The merged slices an estimate needs at least: with fewer, there is none.
pub const ETA_MIN_SAMPLE: usize = 5;

/// A request's quote (specialists §5.1): the tasks intake planned for it, whether they wait for the owner's go, and
/// an estimate of the time they take. The engine adds none of a held quote's slices to the plan.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Quote {
    /// The request, `R<n>`.
    pub request: String,
    /// The plan step that took it in.
    pub step: String,
    /// Its tasks: the slices intake planned for it.
    pub tasks: u32,
    /// `[owner] quote_hold_over` when the quote was read.
    pub hold_over: u32,
    /// More tasks than `hold_over`, no go of the owner's names the request after intake planned it, and no cancel
    /// names it.
    pub held: bool,
    /// A cancel of the owner's names the request ([`request_cancelled`]): its plan is dropped, never added, and
    /// waits for no go.
    pub cancelled: bool,
    /// Intake's `request.planned` line of its step is in the ledger. A plan without one waits for no go: no go can
    /// follow a line that is not there, so only dropping the plan ends a held one.
    pub recorded: bool,
    /// About how many minutes the tasks take ([`eta_minutes`]); `None` while too few slices have merged.
    pub eta_min: Option<u32>,
    /// How many merged slices the estimate rests on.
    pub eta_sample: u32,
}

impl Quote {
    /// The quote in one line: `R3: 22 tasks, ~9 h (from 20 merged slices)`.
    pub fn line(&self) -> String {
        let eta = match self.eta_min {
            Some(m) => format!("~{} (from {} merged slices)", duration_words(m), self.eta_sample),
            None => "no estimate yet".to_string(),
        };
        format!(
            "{}: {} task{}, {eta}",
            self.request,
            self.tasks,
            if self.tasks == 1 { "" } else { "s" }
        )
    }

    /// Why a held quote waits, and the owner's ways on: the go that lets it on, or the cancel that drops it.
    pub fn waits(&self) -> String {
        let id = &self.request;
        if !self.recorded {
            return format!(
                "{id}'s plan waits with no intake line found in the ledger: {}, over quote_hold_over ({}); no go lets \
                 it on, `caster cancel {id}` drops it",
                self.line(),
                self.hold_over
            );
        }
        format!(
            "{id}'s quote waits for the owner's go: {}, over quote_hold_over ({}); `caster go --request {id}` lets its \
             slices into the plan, `caster cancel {id}` drops them",
            self.line(),
            self.hold_over
        )
    }
}

/// Minutes in words: `45 min`, `9 h`, `3 days`.
fn duration_words(min: u32) -> String {
    match min {
        0..=89 => format!("{} min", min.max(1)),
        90..=2879 => format!("{} h", min.div_ceil(60)),
        _ => format!("{} days", min.div_ceil(1440)),
    }
}

/// The quote of the plan that waits in `@ops/engine/plan.json`, when it is a request's (specialists §5.1): the
/// engine-written `request.planned` line of the plan's step names the request, else the plan's first entry that
/// names one does (so a plan that lost its line is a request's still, and no go can let it on). `None` for a
/// milestone's plan. Its tasks are the larger of the line's slices and the plan's entries; it is held when they are
/// more than `hold_over` and no `go` act naming the request follows that line in ledger order (a go before intake,
/// or one of an earlier plan, lets nothing on) and no `cancel` act names the request (one does: the quote is
/// `cancelled`, its plan is dropped, never added). The estimate assumes `parallel` slices at once (`[engine]
/// max_agents`). `events` must hold the lines of every kind of [`QUOTE_KINDS`]; the estimate needs only some.
pub fn plan_quote(events: &[LedgerLine], plan: &EnginePlan, hold_over: u32, parallel: u32) -> Option<Quote> {
    let planned = events.iter().enumerate().find_map(|(i, l)| match &l.event {
        Event::RequestPlanned(p) if l.src.engine == Some(true) && p.step == plan.step => {
            request_number(&p.request).map(|n| (i, n, p.slices.len()))
        }
        _ => None,
    });
    let (at, n, listed) = match planned {
        Some((i, n, listed)) => (Some(i), n, listed),
        None => (None, plan.slices.iter().find_map(|e| request_number(&e.request))?, 0),
    };
    let tasks = u32::try_from(listed.max(plan.slices.len())).unwrap_or(u32::MAX);
    let gone = at.is_some_and(|at| {
        events[at + 1..].iter().any(|l| match &l.event {
            Event::OwnerAct(a) => {
                a.provenance.is_some()
                    && a.act == ActKind::Go
                    && a.request.as_deref().and_then(request_number) == Some(n)
            }
            _ => false,
        })
    });
    let cancelled = request_cancelled(events, n);
    let (eta_min, eta_sample) = eta_minutes(events, tasks, parallel);
    Some(Quote {
        request: request_id(n),
        step: plan.step.clone(),
        tasks,
        hold_over,
        held: tasks > hold_over && !gone && !cancelled,
        cancelled,
        recorded: at.is_some(),
        eta_min,
        eta_sample,
    })
}

/// About how many minutes `tasks` slices take at this project's pace, and how many merged slices that rests on: the
/// median time from a slice's first step (`step.started` or `lane.started` naming it) to its `merged` line, over the
/// newest [`ETA_WINDOW`] merged slices, times the rounds of `parallel` slices at once. `None` with fewer than
/// [`ETA_MIN_SAMPLE`] such slices. A rough figure: dependencies serialize slices, waits on the owner stretch them.
pub fn eta_minutes(events: &[LedgerLine], tasks: u32, parallel: u32) -> (Option<u32>, u32) {
    let mut first: std::collections::HashMap<&str, DateTime<Utc>> = std::collections::HashMap::new();
    let mut merged: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut leads: Vec<i64> = Vec::new();
    for l in events {
        let started = match &l.event {
            Event::StepStarted(s) => s.slice.as_deref(),
            Event::LaneStarted(s) => s.id.as_deref(),
            _ => None,
        };
        if let Some(id) = started.map(str::trim).filter(|id| !id.is_empty()) {
            first.entry(id).or_insert(l.ts);
        }
        if let Event::Merged(m) = &l.event {
            let id = m.id.trim();
            if !merged.insert(id) {
                continue;
            }
            if let Some(start) = first.get(id).filter(|s| **s <= l.ts) {
                leads.push((l.ts - *start).num_seconds());
            }
        }
    }
    let from = leads.len().saturating_sub(ETA_WINDOW);
    let window = &mut leads[from..];
    let sample = u32::try_from(window.len()).unwrap_or(u32::MAX);
    if window.len() < ETA_MIN_SAMPLE {
        return (None, sample);
    }
    window.sort_unstable();
    let median_s = window[window.len() / 2];
    let rounds = i64::from(tasks.div_ceil(parallel.max(1)));
    let min = median_s.saturating_mul(rounds).saturating_add(59) / 60;
    (Some(u32::try_from(min.max(1)).unwrap_or(u32::MAX)), sample)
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

/// What a prompt asks of the specialists (specialists §5.1), when [`match_request`] reads it as a request or a
/// cancel. The acts carry no request ID for a request and no provenance: the caller assigns both under the ops lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestMatch {
    /// `<Name>, <text>`, `<Name>: <text>` or `<A> e <B>, <text>`: a `request` act whose `to` holds the IDs named,
    /// each once and in the order named, and whose `text` is the rest of the prompt.
    Request(OwnerAct),
    /// `<cancel word> R<n>`: a `cancel` act naming `R<n>`.
    Cancel(OwnerAct),
    /// Names that read as more than one set of specialists: each reading's IDs. Nothing is recorded.
    Ambiguous(Vec<Vec<String>>),
}

/// The longest name part a vocative reads, in bytes and in words: one or two display names.
const VOCATIVE_MAX_BYTES: usize = 160;
const VOCATIVE_MAX_WORDS: usize = 16;

/// The request or cancel a trimmed prompt is, when it is one of the prompt forms of specialists §5.1:
///
/// - the vocative `<Name>, <text>` or `<Name>: <text>`: the prompt splits at its first `,` or `:`, the name part
///   on the first line and the text after it not empty (it may span lines). The name part is one name, or two
///   joined by a standalone `e`; every name is a specialist's display name or a team word of the locale (`Equipe`,
///   `Pessoal`, `Head`, ...), which the Head answers. A specialist's ID is no vocative: IDs are plain words that
///   start ordinary sentences, so they are for `caster request`. Each way of reading the name part in which every
///   name resolves is a reading; several readings with different specialists are [`RequestMatch::Ambiguous`];
/// - `<cancel word> R<n>` (`cancela R12`), and nothing else on the line.
///
/// Anything else is no request, including a name that does not resolve: the prompt is then an ordinary one.
/// Whether the prompt may make the act (the vocative on, the entrypoint allowlisted, no agent or relay) is the
/// UserPromptSubmit handler's check.
pub fn match_request(prompt: &str, loc: &Locale, cfg: &ProjectConfig) -> Option<RequestMatch> {
    let p = prompt.trim();
    if p.is_empty() {
        return None;
    }
    if let Some(a) = cancel_form(p, loc) {
        return Some(RequestMatch::Cancel(a));
    }
    let sep = p.find([',', ':'])?;
    let (names, text) = (&p[..sep], p[sep + 1..].trim());
    // Two display names fit well within the bound; a longer head is a sentence, and reading it every way would
    // cost the hook its time.
    if names.len() > VOCATIVE_MAX_BYTES || names.contains(['\n', '\r']) || text.is_empty() {
        return None;
    }
    let tokens: Vec<&str> = names.split_whitespace().collect();
    if tokens.is_empty() || tokens.len() > VOCATIVE_MAX_WORDS {
        return None;
    }
    // One name, or two split at each standalone `e` in turn.
    let mut splits: Vec<Vec<String>> = vec![vec![tokens.join(" ")]];
    for i in 1..tokens.len().saturating_sub(1) {
        if tokens[i].eq_ignore_ascii_case("e") {
            splits.push(vec![tokens[..i].join(" "), tokens[i + 1..].join(" ")]);
        }
    }
    let mut readings: Vec<Vec<String>> = Vec::new();
    for split in splits {
        for reading in resolve_names(cfg, loc, &split) {
            let mut key = reading.clone();
            key.sort();
            if !readings.iter().any(|r| {
                let mut k = r.clone();
                k.sort();
                k == key
            }) {
                readings.push(reading);
            }
        }
    }
    match readings.len() {
        0 => None,
        1 => {
            let mut a = act(ActKind::Request, None);
            a.to = readings.remove(0);
            a.text = Some(text.to_string());
            Some(RequestMatch::Request(a))
        }
        _ => Some(RequestMatch::Ambiguous(readings)),
    }
}

/// `<cancel word> R<n>`, ignoring case and a final `.` or `!`; the act names `R<n>` in its written form.
fn cancel_form(p: &str, loc: &Locale) -> Option<OwnerAct> {
    if p.contains(['\n', '\r']) {
        return None;
    }
    let p = p.trim_end_matches(['.', '!']).trim_end();
    let (word, id) = p.rsplit_once(char::is_whitespace)?;
    let n = request_number(id)?;
    if !norm_words(loc.cancel.iter()).contains(&norm(word)) {
        return None;
    }
    let mut a = act(ActKind::Cancel, None);
    a.request = Some(request_id(n));
    Some(a)
}

/// Every reading of `names` in which each name resolves (a display name two specialists share gives one reading
/// per specialist), as IDs, each once, in the order named; none when a name does not resolve.
fn resolve_names(cfg: &ProjectConfig, loc: &Locale, names: &[String]) -> Vec<Vec<String>> {
    let mut readings: Vec<Vec<String>> = vec![Vec::new()];
    for name in names {
        let ids = match vocative_target(cfg, loc, name) {
            RequestTarget::One(id) => vec![id],
            RequestTarget::Ambiguous(ids) => ids,
            _ => return Vec::new(),
        };
        let mut next = Vec::new();
        for r in &readings {
            for id in &ids {
                let mut r = r.clone();
                if !r.contains(id) {
                    r.push(id.clone());
                }
                next.push(r);
            }
        }
        readings = next;
    }
    readings
}

/// The specialist a name in a vocative addresses: `head` or a team word of the locale is the Head's; else a
/// display name, compared as CFG034 compares them ([`crate::locale::norm_word`]). Never an ID (see
/// [`match_request`]).
fn vocative_target(cfg: &ProjectConfig, loc: &Locale, name: &str) -> RequestTarget {
    let n = crate::locale::norm_word(name);
    if n.is_empty() {
        return RequestTarget::Unknown;
    }
    if n == HEAD || norm_words(loc.team.iter()).contains(&n) {
        return RequestTarget::One(HEAD.to_string());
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

/// The owner act a trimmed prompt is, when it matches one exactly (architecture §10.4):
///
/// - a go word or a hold word (the locale's and `[owner]`'s, ignoring case and a final `.` or `!`), with an
///   optional reason after `:`, ` - `, ` — `, `--reason` or in final parentheses: `hold: waiting for CI`;
/// - a sign-off word and a gate: `signoff release-1`;
/// - `allow-protected <ID>`, optionally with `--path <glob>` pairs (0.2's form), or `allow-protected <ID> <sha8>`
///   with `--path <glob>` and `--loosen <item>.<field>=<value>` pairs: the refused commit's hex digits, which the
///   handler checks and resolves ([`allow_shape`], [`refused_commit`]) before it records the full commit;
/// - an accept word of the locale (`accept`, `aceito`), a slice ID and the hex digits of the refused commit:
///   `accept <ID> <sha8>` (specialists §6.5), which the handler checks and resolves against the slice's open
///   `REBASELINE_PENDING` refusal ([`refused_commit_of`]) before it records the full commit; a third word that is
///   not [`SHA_PREFIX_MIN`] to 64 hex digits makes no act, so a sentence such as `accept the face` stays a prompt;
/// - `attest-private` (the handler fills the remote URL from the configured remote);
/// - a machine word alone (the locale's: `machine`, in pt-BR also `libera a máquina`), ignoring case and a final `.`
///   or `!`, with no reason: the proof jobs queued for the machine run now (specialists §8);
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
    // The machine words, typed alone: no reason, so a sentence that starts with one stays the model's.
    if norm_words(loc.machine.iter()).contains(&norm(p)) {
        return Some(act(ActKind::Machine, None));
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
    if let [word, id, sha] = tokens.as_slice()
        && norm_words(loc.accept.iter()).contains(&norm(word))
        && is_token(id)
        && (SHA_PREFIX_MIN..=64).contains(&sha.len())
        && sha.bytes().all(|b| b.is_ascii_hexdigit())
    {
        let mut a = act(ActKind::Accept, None);
        a.id = Some((*id).to_string());
        a.sha = Some((*sha).to_string());
        return Some(a);
    }
    match tokens.first().map(|t| t.to_ascii_lowercase()).as_deref() {
        Some("allow-protected") => allow_protected(&tokens[1..]),
        Some("attest-private") if tokens.len() == 1 => Some(act(ActKind::AttestPrivate, None)),
        _ => None,
    }
}

/// The hold or go of one specialist a trimmed prompt is (R-SPEC-05), read only where [`match_owner_act`] found no
/// act: a go word or a hold word (the locale's and `[owner]`'s, ignoring case), then, after a space and with no
/// colon between, exactly the ID or display name of a specialist the config declares ([`request_target`]: case, a
/// final `.` or `!` and spacing ignored), with an optional reason as [`match_owner_act`] takes one (`--reason`, final
/// parentheses, after a `:`, ` - ` or ` — `): `hold Ana Maria`, `go alpha: checked`. A word right before a colon
/// is no such act (`hold: <Name>` stays the hold of all work, which the handler refuses), and a name no declared
/// specialist has makes no act: the prompt is then an ordinary one, never a hold or go of all work. The act names
/// the specialist by ID and has no provenance.
pub fn match_specialist_act(prompt: &str, loc: &Locale, cfg: &ProjectConfig) -> Option<OwnerAct> {
    let p = prompt.trim();
    if p.is_empty() || p.contains(['\n', '\r']) || cfg.specialists.is_empty() {
        return None;
    }
    let (head, reason) = split_reason(p);
    let tokens: Vec<&str> = head.split_whitespace().collect();
    let go = norm_words(loc.go.iter().chain(&cfg.owner.go_words));
    let hold = norm_words(loc.hold.iter().chain(&cfg.owner.hold_words));
    let words = go
        .iter()
        .map(|w| (ActKind::Go, w))
        .chain(hold.iter().map(|w| (ActKind::Hold, w)));
    for (kind, w) in words {
        let wt: Vec<&str> = w.split(' ').collect();
        if tokens.len() <= wt.len() || !tokens.iter().zip(&wt).all(|(a, b)| a.to_lowercase() == *b) {
            continue;
        }
        let name = tokens[wt.len()..].join(" ");
        if let RequestTarget::One(id) = request_target(cfg, &name)
            && cfg.specialists.contains_key(&id)
        {
            let mut a = act(kind, reason);
            a.specialist = Some(id);
            return Some(a);
        }
    }
    None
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

/// `allow-protected <ID> [<sha8>] [--path <glob>]... [--loosen <item>.<field>=<value>]...`, each flag also as
/// `--flag=value`. The sha8 is the token right after the ID when it is all hex digits, or `--sha <hex>` as the
/// terminal spells it, given once; its length and the commit it names are the handler's to check, so `act.sha`
/// holds the digits as typed. Each value is one whitespace-free token, and in the new form (a commit or a loosening)
/// none starts with `--`, so a flag missing its value never becomes the next flag's; 0.2's form reads its `--path`
/// values as it did. Anything else makes no act.
fn allow_protected(args: &[&str]) -> Option<OwnerAct> {
    let (id, mut rest) = args.split_first()?;
    if !is_token(id) {
        return None;
    }
    let mut sha = None;
    if let Some((first, tail)) = rest.split_first()
        && first.bytes().all(|b| b.is_ascii_hexdigit())
    {
        sha = Some((*first).to_string());
        rest = tail;
    }
    let (mut paths, mut loosen) = (Vec::new(), Vec::new());
    while let Some((flag, tail)) = rest.split_first() {
        let (name, value) = match flag.split_once('=') {
            Some((name, value)) if matches!(name, "--path" | "--loosen" | "--sha") => {
                rest = tail;
                (name, value)
            }
            _ if matches!(*flag, "--path" | "--loosen" | "--sha") => {
                let (value, tail) = tail.split_first()?;
                rest = tail;
                (*flag, *value)
            }
            _ => return None,
        };
        if value.is_empty() {
            return None;
        }
        match name {
            "--path" => paths.push(value.to_string()),
            "--loosen" => loosen.push(value.to_string()),
            _ if sha.is_none() => sha = Some(value.to_string()),
            _ => return None,
        }
    }
    let new_form = sha.is_some() || !loosen.is_empty();
    if new_form && sha.iter().chain(&paths).chain(&loosen).any(|v| v.starts_with("--")) {
        return None;
    }
    let mut a = act(ActKind::AllowProtected, None);
    a.id = Some((*id).to_string());
    a.sha = sha;
    a.paths = paths;
    a.loosen = loosen;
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

    /// R-SPEC-05: a hold or go that names one specialist holds or lets go that one alone; it never moves the hold on
    /// all work, which never lifts it either, and an act without a provenance is no act.
    #[test]
    fn specialist_hold_and_the_hold_on_all_work_stay_apart() {
        let one = |kind: ActKind, id: &str, reason: Option<&str>| {
            let mut a = act(kind, reason.map(str::to_string));
            a.specialist = Some(id.into());
            a
        };
        let ev = vec![
            line(0, one(ActKind::Hold, "alpha", Some("off track")), true),
            line(1, act(ActKind::Hold, None), true),
            line(2, one(ActKind::Hold, "alpha", None), true),
            line(3, one(ActKind::Hold, "beta", None), true),
            line(4, one(ActKind::Go, "beta", None), true),
            line(5, act(ActKind::Go, None), true),
            line(6, one(ActKind::Hold, "gamma", None), false),
        ];
        assert!(
            !hold_state(&ev).active,
            "the go of all work lifted the hold of all work"
        );
        let held = held_specialists(&ev);
        assert_eq!(held.len(), 1, "{held:#?}");
        assert_eq!(
            (held[0].specialist.as_str(), held[0].since, held[0].reason.as_deref()),
            ("alpha", Some(t(0)), Some("off track"))
        );
        // A go of one specialist leaves the hold of all work as it is.
        let ev = vec![
            line(0, act(ActKind::Hold, None), true),
            line(1, one(ActKind::Go, "alpha", None), true),
        ];
        assert!(hold_state(&ev).active);
        assert!(!moves_the_hold(&one(ActKind::Go, "alpha", None)));
        assert!(!moves_the_hold(&one(ActKind::Hold, "alpha", None)));
        assert!(
            moves_the_hold(&one(ActKind::Hold, " ", None)),
            "a blank name is the hold of all work"
        );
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

    /// The scope of a project without specialists: every `specialists/*` canon and proof, no instrument.
    fn no_specialists() -> CharterScope {
        CharterScope::of(&ProjectConfig::default()).unwrap()
    }

    /// A `merge.refused` of `id` for protected paths at commit `sha`.
    fn refusal(min: i64, id: &str, sha: &str) -> LedgerLine {
        let mut r = MergeRefused::default();
        r.id = id.into();
        r.code = "PROTECTED_PATH_TOUCHED".into();
        r.paths = vec!["caster.toml".into()];
        r.sha = sha.into();
        LedgerLine::new(t(min), Source::default(), Event::MergeRefused(r))
    }

    fn allow(id: &str, sha: Option<&str>, paths: &[&str]) -> OwnerAct {
        let mut a = act(ActKind::AllowProtected, None);
        a.id = Some(id.into());
        a.sha = sha.map(str::to_string);
        a.paths = paths.iter().map(|p| (*p).to_string()).collect();
        a
    }

    fn p(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn allowed_protected_covers_slice_and_paths() {
        let scope = no_specialists();
        let ok = |ev: &[LedgerLine], id: &str, paths: &[String]| allowed_protected(ev, id, paths, &scope, "");
        let a = allow("G1-S2", None, &["caster.toml", ".github/workflows/**"]);
        let ev = vec![line(0, a.clone(), true)];
        assert!(ok(&ev, "G1-S2", &p(&["caster.toml"])));
        assert!(ok(&ev, "G1-S2", &p(&[".github/workflows/ci.yml", "./caster.toml"])));
        assert!(ok(&ev, "G1-S2", &p(&[".github\\workflows\\ci.yml"])));
        assert!(
            !ok(&ev, "G1-S2", &p(&["caster.toml", "AGENTS.md"])),
            "AGENTS.md is not covered"
        );
        assert!(!ok(&ev, "G1-S3", &p(&["caster.toml"])), "another slice");
        assert!(!ok(&[line(0, a.clone(), false)], "G1-S2", &p(&["caster.toml"])));
        let ev = vec![line(0, allow("G1-S3", None, &[]), true)];
        assert!(ok(&ev, "G1-S3", &p(&["AGENTS.md", ".caster/hooks/pre-commit"])));
        assert!(!ok(&[], "G1-S3", &[]));
        let ev = vec![line(0, allow("G1-S4", None, &["docs/process/*"]), true)];
        assert!(ok(&ev, "G1-S4", &p(&["docs/process/STATUS.md"])));
        assert!(
            !ok(&ev, "G1-S4", &p(&["docs/process/reviews/a.md"])),
            "* stays in one dir"
        );
    }

    /// Protected paths outside a specialist's directory and the instruments keep 0.2's Allow: an act's `sha`, set,
    /// absent or naming another commit, the commit judged and the refusals in the ledger change nothing for them.
    #[test]
    fn allow_covers_ordinary_protected_paths_without_sha() {
        let scope = no_specialists();
        let ordinary = p(&["caster.toml", ".github/workflows/ci.yml", "tools/proof/judge.py"]);
        let head = "a".repeat(40);
        for sha in [None, Some(head.as_str()), Some("0123456789abcdef")] {
            for judged in ["", head.as_str(), "b"] {
                let every = vec![refusal(0, "G1-S2", &head), line(1, allow("G1-S2", sha, &[]), true)];
                assert!(
                    allowed_protected(&every, "G1-S2", &ordinary, &scope, judged),
                    "{sha:?} {judged}"
                );
                let globs = vec![line(
                    1,
                    allow("G1-S2", sha, &["caster.toml", ".github/**", "tools/**"]),
                    true,
                )];
                assert!(
                    allowed_protected(&globs, "G1-S2", &ordinary, &scope, judged),
                    "{sha:?} {judged}"
                );
                let short = vec![line(1, allow("G1-S2", sha, &["caster.toml"]), true)];
                assert!(
                    !allowed_protected(&short, "G1-S2", &ordinary, &scope, judged),
                    "{sha:?} {judged}"
                );
            }
        }
    }

    /// For a specialist's directory and the instruments, an act without paths covers nothing, and an act counts only
    /// at the commit of the slice's latest protected refusal, while that is the commit the merge judges.
    #[test]
    fn empty_paths_allow_covers_no_specialist_path() {
        let mut cfg = ProjectConfig::default();
        cfg.proof.instrument_paths = p(&["bench/judges/**"]);
        let scope = CharterScope::of(&cfg).unwrap();
        let (a, b) = ("a".repeat(40), "b".repeat(40));
        let canon = p(&["specialists/alpha/canon/charter.md"]);
        let ok =
            |ev: &[LedgerLine], paths: &[String], judged: &str| allowed_protected(ev, "DOC0-S1", paths, &scope, judged);

        // Without paths, with or without the refusal's commit: none of them.
        for sha in [None, Some(a.as_str())] {
            let ev = vec![refusal(0, "DOC0-S1", &a), line(1, allow("DOC0-S1", sha, &[]), true)];
            assert!(!ok(&ev, &canon, &a), "{sha:?}");
            assert!(!ok(&ev, &p(&["bench/judges/score.py"]), &a), "{sha:?}");
            assert!(ok(&ev, &p(&["caster.toml"]), &a), "an ordinary path still is");
            assert!(!ok(&ev, &p(&["caster.toml", "Specialists/Alpha/Canon/x.md"]), &a));
        }
        // With the paths: only at the latest refusal's commit, judged at that commit, in any case.
        let at = |sha: &str| {
            vec![
                refusal(0, "DOC0-S1", &a),
                line(
                    1,
                    allow("DOC0-S1", Some(sha), &["specialists/alpha/**", "bench/judges/**"]),
                    true,
                ),
            ]
        };
        assert!(ok(&at(&a), &canon, &a));
        assert!(ok(&at(&a.to_uppercase()), &p(&["bench/judges/score.py"]), &a));
        assert!(
            !ok(&at(&a), &p(&["bench/judges/score.py", "caster.toml"]), &a),
            "caster.toml is not in its paths"
        );
        assert!(!ok(&at(&a), &canon, &b), "the lane moved after the refusal");
        assert!(!ok(&at(&b), &canon, &b), "a commit no refusal names");
        assert!(!ok(&at(&a[..8]), &canon, &a), "an act names the commit in full");
        let mut newer = at(&a);
        newer.push(refusal(2, "DOC0-S1", &b));
        assert!(!ok(&newer, &canon, &b), "an older refusal's commit");
        assert!(
            !ok(&newer, &canon, &a),
            "an older refusal's commit, even at that commit"
        );
        newer.push(line(
            3,
            allow("DOC0-S1", Some(&b), &["specialists/alpha/canon/*"]),
            true,
        ));
        assert!(ok(&newer, &canon, &b));
        // A refusal of another slice or code, or one without a commit, binds nothing.
        let mut other = vec![
            refusal(0, "DOC0-S2", &a),
            line(1, allow("DOC0-S1", Some(&a), &["specialists/**"]), true),
        ];
        assert!(!ok(&other, &canon, &a));
        other.push(refusal(2, "DOC0-S1", ""));
        assert!(!ok(&other, &canon, &a));
        assert!(!ok(&other, &canon, ""));
        let mut scope_code = refusal(0, "DOC0-S1", &a);
        if let Event::MergeRefused(r) = &mut scope_code.event {
            r.code = "CHARTER_SCOPE".into();
        }
        let ev = vec![
            scope_code,
            line(1, allow("DOC0-S1", Some(&a), &["specialists/**"]), true),
        ];
        assert!(!ok(&ev, &canon, &a));
        // The ordinary and the bound paths of one refusal, by two acts.
        let ev = vec![
            refusal(0, "DOC0-S1", &a),
            line(1, allow("DOC0-S1", None, &[]), true),
            line(
                2,
                allow("DOC0-S1", Some(&a), &["specialists/alpha/canon/charter.md"]),
                true,
            ),
        ];
        assert!(ok(&ev, &p(&["caster.toml", "specialists/alpha/canon/charter.md"]), &a));
        assert!(!ok(&ev, &p(&["caster.toml", "specialists/alpha/canon/other.md"]), &a));
        // A file name with glob characters, named as the refusal prints it, is covered by that name.
        let odd = "specialists/alpha/canon/notes[1].md";
        let ev = vec![
            refusal(0, "DOC0-S1", &a),
            line(1, allow("DOC0-S1", Some(&a), &[odd]), true),
        ];
        assert!(ok(&ev, &p(&[odd]), &a));
        // Windows spellings of a scoped path are bound too.
        let ev = vec![refusal(0, "DOC0-S1", &a), line(1, allow("DOC0-S1", None, &[]), true)];
        for alias in [
            "specialists/alpha/canon./charter.md",
            "SPECIA~1/alpha/proof/exam.toml",
            "specialists",
        ] {
            assert!(!ok(&ev, &p(&[alias]), &a), "{alias}");
        }
    }

    /// `--sha` resolves against the slice's latest protected refusal only: 8 to 64 hex digits that begin its
    /// commit, while no merge of the slice follows it.
    #[test]
    fn refused_commit_resolves_the_latest_refusal_only() {
        let (a, b) = ("a1b2c3d4".repeat(5), "b".repeat(40));
        let ev = vec![refusal(0, "DOC0-S1", &a), refusal(1, "DOC0-S2", &b)];
        assert_eq!(refused_commit(&ev, "DOC0-S1", "a1b2c3d4"), Ok(a.clone()));
        assert_eq!(refused_commit(&ev, " DOC0-S1 ", "A1B2C3D4A1"), Ok(a.clone()));
        assert_eq!(refused_commit(&ev, "DOC0-S1", &a.to_uppercase()), Ok(a.clone()));
        let long = "a".repeat(65);
        for bad in ["a1b2c3d", "a1b2c3dx", "", "a1b2 c3d4", long.as_str()] {
            let e = refused_commit(&ev, "DOC0-S1", bad).unwrap_err();
            assert!(e.contains("is not a commit"), "{bad}: {e}");
        }
        let e = refused_commit(&ev, "DOC0-S1", "bbbbbbbb").unwrap_err();
        assert!(e.contains("which is a1b2c3d4"), "{e}");
        assert!(
            refused_commit(&ev, "DOC0-S3", "bbbbbbbb")
                .unwrap_err()
                .contains("no open protected refusal")
        );
        // A newer refusal replaces the older one.
        let mut moved = ev.clone();
        moved.push(refusal(2, "DOC0-S1", &b));
        assert!(refused_commit(&moved, "DOC0-S1", "a1b2c3d4").is_err());
        assert_eq!(refused_commit(&moved, "DOC0-S1", "bbbbbbbb"), Ok(b.clone()));
        // A merge of the slice closes it; a refusal without a commit names none.
        let mut merged = ev.clone();
        let mut m = caster_contracts::ledger::MergedEvent::default();
        m.id = "DOC0-S1".into();
        merged.push(LedgerLine::new(t(3), Source::default(), Event::Merged(m)));
        assert!(refused_commit(&merged, "DOC0-S1", "a1b2c3d4").is_err());
        assert!(refused_commit(&[refusal(0, "DOC0-S1", "")], "DOC0-S1", "a1b2c3d4").is_err());
    }

    /// A lane can make a commit whose first digits are those of a commit the owner saw refused: digits that begin
    /// two refused commits, of this slice or another, bind neither; more digits tell them apart.
    #[test]
    fn refused_commit_refuses_digits_of_two_refused_commits() {
        let seen = format!("a1b2c3d4{}", "0".repeat(32));
        let made = format!("A1B2C3D4{}", "f".repeat(32));
        let ev = vec![refusal(0, "DOC0-S1", &seen), refusal(1, "DOC0-S1", &made)];
        let e = refused_commit(&ev, "DOC0-S1", "a1b2c3d4").unwrap_err();
        assert!(e.contains("begins more than one refused commit"), "{e}");
        assert!(
            e.contains(&made.to_ascii_lowercase()) && e.contains(&seen),
            "both in full: {e}"
        );
        assert_eq!(
            refused_commit(&ev, "DOC0-S1", "a1b2c3d4f"),
            Ok(made.to_ascii_lowercase())
        );
        assert!(
            refused_commit(&ev, "DOC0-S1", "a1b2c3d40").is_err(),
            "the older one binds nothing"
        );
        // Another slice's refused commit counts too; the same commit refused twice is one commit.
        let ev = vec![refusal(0, "DOC0-S2", &seen), refusal(1, "DOC0-S1", &made)];
        assert!(refused_commit(&ev, "DOC0-S1", "A1B2C3D4").is_err());
        let ev = vec![
            refusal(0, "DOC0-S2", &made),
            refusal(1, "DOC0-S1", &made.to_ascii_lowercase()),
        ];
        assert_eq!(
            refused_commit(&ev, "DOC0-S1", "a1b2c3d4"),
            Ok(made.to_ascii_lowercase())
        );
    }

    #[test]
    fn allow_shape_checks_the_parts_in_order() {
        let (paths, loosen) = (p(&["specialists/alpha/**"]), p(&["exam.item.threshold=0.08"]));
        assert_eq!(allow_shape(None, &[], &[]), Ok(()));
        assert_eq!(allow_shape(None, &paths, &[]), Ok(()));
        assert_eq!(allow_shape(Some("a1b2c3d4"), &paths, &loosen), Ok(()));
        assert_eq!(
            allow_shape(None, &paths, &p(&["threshold=1"])),
            Err(AllowFault::Loosen("threshold=1".into()))
        );
        assert_eq!(allow_shape(Some(" "), &paths, &[]), Err(AllowFault::BlankSha));
        assert_eq!(allow_shape(None, &paths, &loosen), Err(AllowFault::LoosenWithoutSha));
        assert_eq!(
            allow_shape(Some("a1b2c3d4"), &[], &[]),
            Err(AllowFault::ShaWithoutPaths)
        );
    }

    /// Specialists §8: the machine words make the `machine` act only typed alone (case, spacing and a final `.` or
    /// `!` aside), in the locale's language and in English, with no reason; the card says who needs the machine, for
    /// how long, and when the jobs run otherwise, in the owner's language.
    #[test]
    fn machine_words_make_the_act_alone_and_the_card_reads_in_the_owners_language() {
        let pt = preset("pt-BR");
        let none = OwnerSection::default();
        for typed in [
            "machine",
            "Machine!",
            "libera a máquina",
            "  Libera  a   Máquina. ",
            "libera a maquina",
        ] {
            let a = match_owner_act(typed, &pt, &none).unwrap_or_else(|| panic!("{typed}"));
            assert_eq!((a.act, a.reason), (ActKind::Machine, None), "{typed}");
        }
        assert_eq!(m("machine").map(|a| a.act), Some(ActKind::Machine));
        for not in [
            "libera a máquina",
            "machine: now",
            "machine learning",
            "the machine",
            "machine now please",
            "libera",
            "machine\nnow",
        ] {
            assert!(m(not).is_none(), "{not}");
        }
        assert!(match_owner_act("libera a máquina: agora", &pt, &none).is_none());
        assert!(match_owner_act("libera a máquina agora", &pt, &none).is_none());
        // The card.
        let names = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            machine_card(&pt, &names(&["alpha"]), 6, true, Some("22:00-06:00")),
            "alpha precisa da tela por ~6 min. Liberar agora? `caster machine` (ou `libera a máquina`) libera; senão \
             espera a janela da noite, 22:00-06:00"
        );
        assert_eq!(
            machine_card(&preset("legacy"), &names(&["alpha", "beta"]), 12, true, None),
            "alpha e beta precisam da tela por ~12 min. Liberar agora? `caster machine` (ou `libera a máquina`) \
             libera; senão espera: `[proof] night` não define janela"
        );
        assert_eq!(
            machine_card(
                &preset("en"),
                &names(&["alpha", "beta", "gamma"]),
                3,
                false,
                Some("01:00-07:00")
            ),
            "alpha, beta and gamma need the machine idle for ~3 min. Release it now? `caster machine` (or `machine`) \
             lets it run; else it waits for the night window, 01:00-07:00"
        );
    }

    /// An approval act waits for a running proof job from a typed prompt, the app and any other surface, never from
    /// the terminal; no other act waits (specialists §7.9).
    #[test]
    fn terminal_allow_is_not_refused_during_proof_job() {
        use caster_contracts::ledger::{AppProvenance, UserPromptProvenance};
        let tty = Provenance::Tty(TtyProvenance::default());
        let prompt = Provenance::UserPrompt(UserPromptProvenance::default());
        let app = Provenance::App(AppProvenance::default());
        assert_eq!(APPROVAL_ACTS, [ActKind::AllowProtected, ActKind::Accept]);
        for kind in APPROVAL_ACTS {
            assert!(!waits_for_proof(*kind, &tty), "the terminal's {kind:?}");
            for from in [&prompt, &app] {
                assert!(waits_for_proof(*kind, from), "{kind:?} from {from:?}");
            }
        }
        let others = [
            ActKind::Hold,
            ActKind::Go,
            ActKind::Signoff,
            ActKind::Answer,
            ActKind::ClaimOrchestrator,
            ActKind::AttestPrivate,
            ActKind::Release,
            ActKind::Charter,
            ActKind::Request,
            ActKind::Cancel,
            ActKind::Hire,
            // It releases work and approves nothing (specialists §8): no wait for a proof job.
            ActKind::Machine,
        ];
        for kind in others {
            for from in [&tty, &prompt, &app] {
                assert!(!waits_for_proof(kind, from), "{kind:?} from {from:?}");
            }
        }
        // The wait in the owner's words.
        assert_eq!(proof_wait(&preset("pt-BR"), Some(4)), "espera a prova terminar, ~4 min");
        assert_eq!(proof_wait(&preset("legacy"), None), "espera a prova terminar");
        assert_eq!(
            proof_wait(&preset("en"), Some(12)),
            "wait for the proof to finish, ~12 min"
        );
        assert_eq!(
            approval_words(ActKind::AllowProtected),
            ("allow-protected", "caster allow-protected")
        );
        let why = proof_wait_reason(ActKind::AllowProtected, &preset("pt-BR"), Some(4));
        assert!(why.contains(": espera a prova terminar, ~4 min ("), "{why}");
        assert!(
            why.ends_with("`caster allow-protected` in a terminal does not wait"),
            "{why}"
        );
        assert_eq!(approval_words(ActKind::Accept), ("accept", "caster baseline accept"));
        let why = proof_wait_reason(ActKind::Accept, &preset("en"), None);
        assert!(
            why.ends_with("`caster baseline accept` in a terminal does not wait"),
            "{why}"
        );
    }

    /// Specialists §6.5, SP19.b: an accept resolves its digits against the slice's open `REBASELINE_PENDING` refusal
    /// only (a protected refusal's commit is no rebaseline's), and counts for the commit that refusal names in ledger
    /// order receipt, refusal, accept, the refusal being the latest: a new lane head, or a proof job that runs again
    /// for the same one, needs a new refusal and a new accept. An act without a provenance, of another slice or of
    /// another kind binds nothing.
    #[test]
    fn accept_binds_to_the_refused_commit() {
        use caster_contracts::proof::Receipt;
        let (first, second) = (
            format!("1a2b3c4d{}", "0".repeat(32)),
            format!("5e6f7a8b{}", "0".repeat(32)),
        );
        let pending = |min: i64, sha: &str| {
            let mut r = MergeRefused::default();
            r.id = "DOC1-S1".into();
            r.code = "REBASELINE_PENDING".into();
            r.paths = vec!["specialists/alpha/proof/exam.toml".into()];
            r.sha = sha.into();
            LedgerLine::new(t(min), Source::default(), Event::MergeRefused(r))
        };
        let receipt = |step: &str, lane: &str| {
            let mut r = Receipt::default();
            r.id = "DOC1-S1".into();
            r.step = step.into();
            r.lane_head = lane.into();
            r
        };
        let ran = |min: i64, r: &Receipt| LedgerLine::new(t(min), Source::default(), Event::ProofRan(r.clone()));
        let accept = |id: &str, sha: &str| {
            let mut a = act(ActKind::Accept, None);
            a.id = Some(id.into());
            a.sha = Some(sha.into());
            a
        };
        let r1 = receipt("001", &first);
        // A protected refusal is no rebaseline's: its commit binds no accept, and an accept's digits do not resolve
        // against it.
        let mut ev = vec![ran(0, &r1), refusal(1, "DOC1-S1", &first)];
        assert_eq!(
            refused_commit_of(&ev, "DOC1-S1", "1a2b3c4d", ErrorCode::RebaselinePending),
            Err("DOC1-S1 has no open rebaseline refusal that names a commit".to_string())
        );
        ev.push(line(2, accept("DOC1-S1", &first), true));
        assert!(!accepted_rebaseline(&ev, "DOC1-S1", &first, &r1));
        // The REBASELINE_PENDING refusal: the digits resolve to its commit in full, in any case.
        let mut ev = vec![ran(0, &r1), pending(1, &first)];
        assert_eq!(
            refused_commit_of(&ev, "DOC1-S1", "1A2B3C4D", ErrorCode::RebaselinePending),
            Ok(first.clone())
        );
        let e = refused_commit_of(&ev, "DOC1-S1", "5e6f7a8b", ErrorCode::RebaselinePending).unwrap_err();
        assert_eq!(
            e,
            "5e6f7a8b is not the commit of DOC1-S1's latest rebaseline refusal, which is 1a2b3c4d"
        );
        assert!(!accepted_rebaseline(&ev, "DOC1-S1", &first, &r1), "no accept yet");
        // Without a provenance, of another slice, or an Allow at that commit: nothing.
        ev.push(line(2, accept("DOC1-S1", &first), false));
        ev.push(line(2, accept("DOC1-S2", &first), true));
        let mut allow = act(ActKind::AllowProtected, None);
        allow.id = Some("DOC1-S1".into());
        allow.sha = Some(first.clone());
        ev.push(line(2, allow, true));
        assert!(!accepted_rebaseline(&ev, "DOC1-S1", &first, &r1));
        // The owner's accept of that commit binds it, for that commit and that receipt only.
        ev.push(line(3, accept("DOC1-S1", &first.to_ascii_uppercase()), true));
        assert!(accepted_rebaseline(&ev, "DOC1-S1", &first, &r1));
        assert!(!accepted_rebaseline(&ev, "DOC1-S1", &second, &r1), "another lane head");
        assert!(!accepted_rebaseline(&ev, " ", &first, &r1));
        let unread = receipt("002", &first);
        assert!(
            !accepted_rebaseline(&ev, "DOC1-S1", &first, &unread),
            "a receipt the events do not hold"
        );
        assert!(rebaseline_refusal(&ev, "DOC1-S1", &r1).is_some_and(|r| r.sha == first));
        // A proof job that runs again for the same commit keeps new candidates: the accept before it binds nothing.
        // Nor does an accept after it that answers the older refusal, which the owner saw before those candidates
        // existed (its digits still resolve, the refusal being open): the merge refuses the new receipt first, and an
        // accept after that refusal binds.
        let r2 = receipt("003", &first);
        ev.push(ran(4, &r2));
        assert!(!accepted_rebaseline(&ev, "DOC1-S1", &first, &r2));
        assert!(
            accepted_rebaseline(&ev, "DOC1-S1", &first, &r1),
            "the older receipt's candidates were accepted"
        );
        assert_eq!(
            rebaseline_refusal(&ev, "DOC1-S1", &r2),
            None,
            "no refusal of r2's candidates yet"
        );
        assert_eq!(
            refused_commit_of(&ev, "DOC1-S1", "1a2b3c4d", ErrorCode::RebaselinePending),
            Ok(first.clone())
        );
        ev.push(line(5, accept("DOC1-S1", &first), true));
        assert!(
            !accepted_rebaseline(&ev, "DOC1-S1", &first, &r2),
            "the accept answers the older refusal"
        );
        ev.push(pending(6, &first));
        assert!(rebaseline_refusal(&ev, "DOC1-S1", &r2).is_some());
        assert!(
            !accepted_rebaseline(&ev, "DOC1-S1", &first, &r2),
            "no accept after the new refusal yet"
        );
        assert!(
            !accepted_rebaseline(&ev, "DOC1-S1", &first, &r1),
            "an accept counts after the latest refusal only"
        );
        ev.push(line(6, accept("DOC1-S1", &first), true));
        assert!(accepted_rebaseline(&ev, "DOC1-S1", &first, &r2));
        // The lane moves: the refusal of its new head is the latest, and the accept of the older commit lifts
        // nothing, at either head; the digits of the older commit no longer resolve.
        let r3 = receipt("004", &second);
        ev.push(ran(7, &r3));
        ev.push(pending(7, &second));
        assert!(!accepted_rebaseline(&ev, "DOC1-S1", &second, &r3));
        assert!(!accepted_rebaseline(&ev, "DOC1-S1", &first, &r2));
        assert!(refused_commit_of(&ev, "DOC1-S1", "1a2b3c4d", ErrorCode::RebaselinePending).is_err());
        assert_eq!(
            refused_commit_of(&ev, "DOC1-S1", "5e6f7a8b", ErrorCode::RebaselinePending),
            Ok(second.clone())
        );
        ev.push(line(8, accept("DOC1-S1", &second), true));
        assert!(accepted_rebaseline(&ev, "DOC1-S1", &second, &r3));
        // Merged: no refusal stays open to accept.
        let mut merged = caster_contracts::ledger::MergedEvent::default();
        merged.id = "DOC1-S1".into();
        ev.push(LedgerLine::new(t(9), Source::default(), Event::Merged(merged)));
        assert!(refused_commit_of(&ev, "DOC1-S1", "5e6f7a8b", ErrorCode::RebaselinePending).is_err());
        assert_eq!(rebaseline_refusal(&ev, "DOC1-S1", &r3), None);
    }

    /// Specialists §6.5: `accept <ID> <sha8>`, with the locale's accept words (pt-BR's `aceito` and `accept`, `en`'s
    /// `accept`), ignoring the word's case; the digits are kept as typed for the handler. A third word that is not 8
    /// to 64 hex digits (so `accept the face` stays a prompt), another word count, or a word of another locale is no
    /// act.
    #[test]
    fn accept_prompt_form_parsed() {
        let pt = preset("pt-BR");
        let read = |p: &str, loc: &Locale| match_owner_act(p, loc, &OwnerSection::default());
        for p in [
            "aceito DOC1-S1 1a2b3c4d",
            "Accept DOC1-S1 1a2b3c4d",
            "  aceito   DOC1-S1   1a2b3c4d ",
        ] {
            let a = read(p, &pt).unwrap_or_else(|| panic!("{p}"));
            assert_eq!(
                (a.act, a.id.as_deref(), a.sha.as_deref(), a.provenance),
                (ActKind::Accept, Some("DOC1-S1"), Some("1a2b3c4d"), None),
                "{p}"
            );
        }
        assert_eq!(
            read("accept DOC1-S1 1A2B3C4D5E6F", &preset("en")).map(|a| (a.act, a.sha)),
            Some((ActKind::Accept, Some("1A2B3C4D5E6F".to_string())))
        );
        for p in [
            "aceito DOC1-S1",
            "aceito DOC1-S1 1a2b3c4d please",
            "aceito DOC1-S1 the new look",
            "accept the new look",
            "aceito DOC1-S1 1a2b3c4g",
            "aceito DOC1 S1 1a2b3c4d",
            "aceito DOC1-S1 1a2b3c4",
            "accept the face",
            "accept this feed",
            "aceito DOC1-S1 1a2b3c4d1a2b3c4d1a2b3c4d1a2b3c4d1a2b3c4d1a2b3c4d1a2b3c4d1a2b3c4d0",
        ] {
            assert_eq!(read(p, &pt), None, "{p}");
        }
        assert_eq!(read("aceito DOC1-S1 1a2b3c4d", &preset("en")), None, "en has no aceito");
    }

    /// The typed form with the refused commit's digits, its paths and its loosenings, each flag in either spelling.
    #[test]
    fn allow_protected_prompt_loosen_form_parsed() {
        let a = m(
            "allow-protected DOC0-S1 A1b2C3d4 --path specialists/alpha/proof/** --loosen exam.item.threshold=0.08 \
                   --loosen=exam.other.runs=3 --path=bench/judges/*",
        )
        .unwrap();
        assert_eq!(
            (a.act, a.id.as_deref(), a.sha.as_deref()),
            (ActKind::AllowProtected, Some("DOC0-S1"), Some("A1b2C3d4")),
            "the digits as typed; the handler resolves them"
        );
        assert_eq!(a.paths, p(&["specialists/alpha/proof/**", "bench/judges/*"]));
        assert_eq!(a.loosen, p(&["exam.item.threshold=0.08", "exam.other.runs=3"]));
        assert!(a.provenance.is_none());
        // The terminal's spelling of the commit reads the same; short or odd digits are the handler's to refuse.
        let b = m("allow-protected DOC0-S1 --path specialists/alpha/proof/** --sha A1b2C3d4").unwrap();
        assert_eq!((b.sha.as_deref(), b.paths.len()), (Some("A1b2C3d4"), 1));
        assert_eq!(
            m("allow-protected DOC0-S1 --sha=a1b").unwrap().sha.as_deref(),
            Some("a1b")
        );
        assert_eq!(m("allow-protected DOC0-S1 cafe").unwrap().sha.as_deref(), Some("cafe"));
        // A loosening without the commit still reads; the handler refuses it with the reason.
        let c = m("allow-protected DOC0-S1 --loosen a.b=c").unwrap();
        assert_eq!((c.sha, c.loosen), (None, p(&["a.b=c"])));
        for not in [
            "allow-protected DOC0-S1 a1b2c3d4 --sha a1b2c3d4",
            "allow-protected DOC0-S1 --sha a1b2c3d4 --sha=a1b2c3d4",
            "allow-protected DOC0-S1 a1b2c3d4 because",
            "allow-protected DOC0-S1 a1b2c3d4 a1b2c3d4",
            "allow-protected DOC0-S1 --path specialists/** a1b2c3d4",
            "allow-protected DOC0-S1 a1b2c3d4 --loosen",
            "allow-protected DOC0-S1 a1b2c3d4 --loosen=",
            "allow-protected DOC0-S1 --sha",
            "allow-protected DOC0-S1 a1b2c3d4 --loosen a.b=some value",
            "allow-protected DOC0-S1 a1b2c3d4\n--path specialists/**",
            "allow-protected DOC0-S1 g1b2c3d4",
            "allow-protected DOC0-S1 a1b2c3d4 --path --loosen",
            "allow-protected DOC0-S1 a1b2c3d4 --path a --loosen --path",
            "allow-protected DOC0-S1 --sha --path --path a",
        ] {
            assert_eq!(m(not), None, "{not:?}");
        }
        // 0.2's form reads a `--path` value as it did.
        assert_eq!(m("allow-protected G1-S2 --path --x").unwrap().paths, p(&["--x"]));
    }

    /// 0.2's short form reads as it did, an act with neither commit nor loosening, and covers the ordinary protected
    /// paths as it did, whatever the ledger's refusals name; no specialist or instrument path.
    #[test]
    fn allow_protected_short_form_still_covers_ordinary_paths() {
        let mut want = act(ActKind::AllowProtected, None);
        want.id = Some("G1-S2".into());
        assert_eq!(m("allow-protected G1-S2"), Some(want.clone()));
        want.paths = p(&["caster.toml", ".github/**"]);
        assert_eq!(
            m("allow-protected G1-S2 --path caster.toml --path=.github/**"),
            Some(want.clone())
        );
        let head = "c".repeat(40);
        let scope = no_specialists();
        for typed in [
            "allow-protected G1-S2",
            "allow-protected G1-S2 --path caster.toml --path=.github/**",
        ] {
            let short = m(typed).unwrap();
            let ev = vec![refusal(0, "G1-S2", &head), line(1, short, true)];
            for judged in ["", head.as_str()] {
                assert!(allowed_protected(
                    &ev,
                    "G1-S2",
                    &p(&["caster.toml", ".github/workflows/ci.yml"]),
                    &scope,
                    judged
                ));
                assert!(
                    !allowed_protected(&ev, "G1-S2", &p(&["specialists/alpha/canon/a.md"]), &scope, judged),
                    "{typed}"
                );
            }
        }
    }

    #[test]
    fn loosen_shape_is_item_field_value() {
        for good in [
            "graphics.capture.threshold=0.08",
            "a.b=c",
            "x-1.y_2=some value",
            "a.b==c",
        ] {
            assert!(loosen_well_formed(good), "{good}");
        }
        for bad in [
            "a=b",
            ".a=b",
            "a.=b",
            "a..b=c",
            "a.b=",
            "a.b= ",
            "a.b",
            "a b.c=d",
            "a.b=c\nd",
            "\u{e9}.b=c",
            "=x",
        ] {
            assert!(!loosen_well_formed(bad), "{bad}");
        }
        assert!(!loosen_well_formed(&format!("a.b={}", "x".repeat(201))));
        assert!(loosen_well_formed(&format!("a.b={}", "x".repeat(200))));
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
    fn charter_record_counts_only_with_the_owner_act_it_names() {
        let charter = |specialist: &str| {
            let mut a = act(ActKind::Charter, Some("tighten the canon".into()));
            a.specialist = Some(specialist.into());
            a
        };
        let record = |min: i64, id: &str, specialist: &str, act_min: i64| {
            let mut c = caster_contracts::ledger::CharterOpened::default();
            c.id = id.into();
            c.specialist = specialist.into();
            c.act = serde_json::to_value(t(act_min)).unwrap().as_str().unwrap().to_string();
            LedgerLine::new(t(min), Source::default(), Event::CharterOpened(c))
        };
        let ev = vec![line(3, charter("alpha"), true), record(3, "DOC0-S1", "alpha", 3)];
        assert!(charter_opened(&ev, "DOC0-S1", "alpha"));
        assert!(charter_opened(&ev, " DOC0-S1 ", "alpha"), "trimmed");
        assert!(!charter_opened(&ev, "DOC0-S2", "alpha"), "another slice");
        assert!(!charter_opened(&ev, "DOC0-S1", "beta"), "another specialist");
        assert!(!charter_opened(&ev, "", "alpha"));
        // One act may open several slices.
        let mut two = ev.clone();
        two.push(record(3, "DOC0-S2", "alpha", 3));
        assert!(charter_opened(&two, "DOC0-S2", "alpha"));

        // The record alone, or with an act that is not its own, opens nothing.
        assert!(!charter_opened(&ev[1..], "DOC0-S1", "alpha"), "no act");
        let refused = [
            vec![line(3, charter("alpha"), false), record(3, "DOC0-S1", "alpha", 3)],
            vec![line(3, charter("beta"), true), record(3, "DOC0-S1", "alpha", 3)],
            vec![line(2, charter("alpha"), true), record(3, "DOC0-S1", "alpha", 3)],
            vec![
                line(3, act(ActKind::AllowProtected, None), true),
                record(3, "DOC0-S1", "alpha", 3),
            ],
        ];
        for (n, ev) in refused.iter().enumerate() {
            assert!(!charter_opened(ev, "DOC0-S1", "alpha"), "case {n}");
        }
        // The hire opens its specialist's preparation and the Head's instrument slices; not another's charter.
        let hire = |specialist: &str| {
            let mut a = act(ActKind::Hire, None);
            a.specialist = Some(specialist.into());
            a.sha = Some("0123456789abcdef0123456789abcdef01234567".into());
            a
        };
        let hired = vec![
            line(5, hire("alpha"), true),
            record(5, "DOC0-S1", "alpha", 5),
            record(5, "CORE0-S2", HEAD, 5),
            record(5, "ART0-S1", "beta", 5),
        ];
        assert!(charter_opened(&hired, "DOC0-S1", "alpha"));
        assert!(charter_opened(&hired, "CORE0-S2", HEAD));
        assert!(!charter_opened(&hired, "ART0-S1", "beta"), "another specialist's hire");
        let refused = [
            vec![line(5, hire("alpha"), false), record(5, "DOC0-S1", "alpha", 5)],
            vec![line(4, hire("alpha"), true), record(5, "DOC0-S1", "alpha", 5)],
            vec![line(5, hire(""), true), record(5, "CORE0-S2", HEAD, 5)],
            vec![line(5, hire("beta"), true), record(5, "DOC0-S1", "alpha", 5)],
            vec![
                line(
                    5,
                    {
                        let mut a = hire("alpha");
                        a.sha = None;
                        a
                    },
                    true,
                ),
                record(5, "DOC0-S1", "alpha", 5),
                record(5, "CORE0-S2", HEAD, 5),
            ],
        ];
        for (n, ev) in refused.iter().enumerate() {
            assert!(
                !charter_opened(ev, "DOC0-S1", "alpha") && !charter_opened(ev, "CORE0-S2", HEAD),
                "hire case {n}"
            );
        }

        let mut garbled = ev.clone();
        if let Event::CharterOpened(c) = &mut garbled[1].event {
            c.act = "yesterday".into();
        }
        assert!(
            !charter_opened(&garbled, "DOC0-S1", "alpha"),
            "an act time that does not parse"
        );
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
    fn intake_outcomes_of_the_engine_close_requests() {
        let outcome = |n: i64, req: &str, planned: bool, engine: bool| {
            let event = if planned {
                let mut p = caster_contracts::ledger::RequestPlanned::default();
                p.request = req.into();
                Event::RequestPlanned(p)
            } else {
                let mut a = caster_contracts::ledger::RequestAnswered::default();
                a.request = req.into();
                Event::RequestAnswered(a)
            };
            let src = if engine { Source::engine() } else { Source::default() };
            LedgerLine::new(t(n), src, event)
        };
        let ev = vec![
            line(0, request("R1"), true),
            line(1, request("R2"), true),
            line(2, request("R3"), true),
            line(3, request("R4"), true),
            outcome(4, "R1", true, true),
            outcome(5, "r002", false, true),
            outcome(6, "R3", true, false),
        ];
        let open: Vec<&str> = open_requests(&ev).iter().filter_map(|a| a.request.as_deref()).collect();
        assert_eq!(
            open,
            ["R3", "R4"],
            "R1 planned, R2 answered; R3's outcome is not the engine's"
        );
        assert!(request_act(&ev, "R1").is_some(), "a closed request keeps its act");
        assert!(REQUEST_KINDS.contains(&"owner.act"));
        for e in &ev {
            assert!(REQUEST_KINDS.contains(&e.event.kind()), "{}", e.event.kind());
            assert!(QUOTE_KINDS.contains(&e.event.kind()), "{}", e.event.kind());
        }
    }

    /// An engine-written `request.planned` of `req` by `step`, with `slices` slices, `min` minutes in.
    fn planned_line(min: i64, req: &str, step: &str, slices: usize) -> LedgerLine {
        let mut p = caster_contracts::ledger::RequestPlanned::default();
        p.request = req.into();
        p.step = step.into();
        p.slices = (1..=slices).map(|i| format!("G1-S{i}")).collect();
        LedgerLine::new(t(min), Source::engine(), Event::RequestPlanned(p))
    }

    /// A go act, naming `req` when given.
    fn go(req: Option<&str>) -> OwnerAct {
        let mut a = act(ActKind::Go, None);
        a.request = req.map(str::to_string);
        a
    }

    #[test]
    fn requests_open_counts_requests_without_outcome_or_cancel() {
        let mut ev = vec![
            line(0, request("R1"), true),
            line(1, request("R2"), true),
            line(2, request("R3"), true),
            line(3, request("R4"), false),
            line(4, cancel("R2"), true),
            planned_line(5, "R3", "20260101-0001-plan", 2),
        ];
        let ids = |ev: &[LedgerLine], now: DateTime<Utc>| -> Vec<String> {
            requests_open(ev, 60, now)
                .iter()
                .filter_map(|a| a.request.clone())
                .collect()
        };
        assert_eq!(
            ids(&ev, t(10)),
            ["R1"],
            "R2 cancelled, R3 taken in, R4 without a provenance is no act"
        );
        ev.push(line(11, request("R5"), true));
        assert_eq!(ids(&ev, t(20)), ["R1", "R5"], "oldest first");
        ev.push(line(21, cancel("r001"), true));
        assert_eq!(ids(&ev, t(30)), ["R5"]);
    }

    #[test]
    fn request_inside_grace_is_not_open() {
        let ev = vec![line(0, request("R1"), true)];
        let at = |secs: i64| t(0) + Duration::seconds(secs);
        assert!(requests_open(&ev, 60, at(59)).is_empty(), "inside the grace");
        assert_eq!(requests_open(&ev, 60, at(60)).len(), 1, "the grace has passed");
        assert_eq!(open_requests(&ev).len(), 1, "open all along");
        assert_eq!(requests_open(&ev, 0, at(0)).len(), 1, "no grace");
        assert!(requests_open(&ev, 0, at(-1)).is_empty(), "a request ahead of now waits");
        assert!(requests_open(&ev, u32::MAX, at(86_400)).is_empty());
    }

    #[test]
    fn a_go_naming_a_request_leaves_the_hold() {
        let hold = line(0, act(ActKind::Hold, Some("lunch".into())), true);
        let ev = vec![
            hold.clone(),
            line(1, go(Some("R3")), true),
            line(2, act(ActKind::Hold, None), true),
        ];
        let h = hold_state(&ev);
        assert!(h.active, "a request's go is no go of all work");
        assert_eq!(h.since, Some(t(0)), "the hold keeps its start");
        assert!(!moves_the_hold(&go(Some("R3"))) && moves_the_hold(&go(None)));
        assert!(moves_the_hold(&act(ActKind::Hold, None)));
        let ev = vec![hold, line(1, go(None), true)];
        assert!(!hold_state(&ev).active);
    }

    #[test]
    fn plan_quote_holds_above_the_threshold_until_a_go_after_intake() {
        let step = "20260101-0001-plan";
        let mut plan = EnginePlan::default();
        plan.step = step.into();
        plan.slices = (1..=3)
            .map(|i| {
                let mut e = caster_contracts::engine::PlanEntry::new(format!("G1-S{i}"), "t", Vec::new());
                e.request = "R3".into();
                e
            })
            .collect();
        let mut ev = vec![
            line(0, request("R3"), true),
            line(1, go(Some("R3")), true),
            planned_line(2, "R3", step, 3),
        ];
        let q = plan_quote(&ev, &plan, 2, 1).unwrap();
        assert_eq!((q.request.as_str(), q.step.as_str(), q.tasks), ("R3", step, 3));
        assert!(q.held, "a go before intake lets nothing on");
        assert!(!plan_quote(&ev, &plan, 3, 1).unwrap().held, "3 tasks are not over 3");
        ev.push(line(3, go(Some("R4")), true));
        ev.push(line(4, go(None), true));
        let mut unproven = go(Some("R3"));
        unproven.provenance = None;
        ev.push(LedgerLine::new(t(5), Source::default(), Event::OwnerAct(unproven)));
        assert!(
            plan_quote(&ev, &plan, 2, 1).unwrap().held,
            "another request's go, a go of all work and a go without provenance let nothing on"
        );
        ev.push(line(6, go(Some("r003")), true));
        assert!(!plan_quote(&ev, &plan, 2, 1).unwrap().held);
        // A go of an earlier plan of the same request lets a later one wait.
        let mut later = plan.clone();
        later.step = "20260101-0009-plan".into();
        ev.push(planned_line(9, "R3", &later.step, 3));
        assert!(plan_quote(&ev, &later, 2, 1).unwrap().held);
        // A plan that lost its line is the request's by its entries, and no go lets it on.
        let mut lost = plan.clone();
        lost.step = "20260101-0010-plan".into();
        ev.push(line(11, go(Some("R3")), true));
        let q = plan_quote(&ev, &lost, 2, 1).unwrap();
        assert!(q.held && !q.recorded && q.request == "R3", "{q:?}");
        assert!(
            q.waits().contains("no intake line found in the ledger"),
            "{}",
            q.waits()
        );
        assert!(plan_quote(&ev, &plan, 2, 1).unwrap().recorded);
        // The plan's entries count when they outnumber the line's slices; a milestone's plan has no quote.
        let short = vec![planned_line(0, "R3", step, 1)];
        assert_eq!(plan_quote(&short, &plan, 2, 1).unwrap().tasks, 3);
        let mut milestone = plan.clone();
        milestone.step = "20260101-0011-plan".into();
        for e in &mut milestone.slices {
            e.request.clear();
        }
        assert_eq!(plan_quote(&ev, &milestone, 0, 1), None);
        // A line another writer appended is no intake outcome.
        let mut forged = planned_line(0, "R7", "20260101-0012-plan", 1);
        forged.src = Source::default();
        let mut p7 = milestone.clone();
        p7.step = "20260101-0012-plan".into();
        assert_eq!(plan_quote(&[forged], &p7, 0, 1), None);
    }

    #[test]
    fn a_cancel_after_intake_drops_the_held_quote() {
        let step = "20260101-0001-plan";
        let mut plan = EnginePlan::default();
        plan.step = step.into();
        plan.slices = (1..=3)
            .map(|i| {
                let mut e = caster_contracts::engine::PlanEntry::new(format!("G1-S{i}"), "t", Vec::new());
                e.request = "R3".into();
                e
            })
            .collect();
        let mut ev = vec![line(0, request("R3"), true), planned_line(1, "R3", step, 3)];
        let q = plan_quote(&ev, &plan, 2, 1).unwrap();
        assert!(q.held && !q.cancelled, "{q:?}");
        assert!(q.waits().ends_with("`caster cancel R3` drops them"), "{}", q.waits());
        // A cancel without a provenance, or of another request, drops nothing.
        let mut unproven = cancel("R3");
        unproven.provenance = None;
        ev.push(LedgerLine::new(t(2), Source::default(), Event::OwnerAct(unproven)));
        ev.push(line(3, cancel("R4"), true));
        assert!(plan_quote(&ev, &plan, 2, 1).unwrap().held);
        assert!(!request_cancelled(&ev, 3));
        ev.push(line(4, cancel("r003"), true));
        assert!(request_cancelled(&ev, 3));
        let q = plan_quote(&ev, &plan, 2, 1).unwrap();
        assert!(q.cancelled && !q.held, "a cancelled quote waits for no go: {q:?}");
        // A quote under the threshold is cancelled too, and the request's line is found by any written form.
        assert!(plan_quote(&ev, &plan, 5, 1).unwrap().cancelled);
        let (l, a) = request_line(&ev, "R003").expect("the request's line");
        assert_eq!((l.ts, a.request.as_deref()), (t(0), Some("R3")));
        assert!(request_line(&ev, "R4").is_none(), "no act opened R4");
    }

    #[test]
    fn eta_is_the_median_lead_time_per_round_of_parallel_slices() {
        let started = |min: i64, id: &str, lane: bool| {
            let event = if lane {
                let mut s = caster_contracts::ledger::LaneStarted::default();
                s.id = Some(id.into());
                Event::LaneStarted(s)
            } else {
                let mut s = caster_contracts::ledger::StepStarted::default();
                s.slice = Some(id.into());
                Event::StepStarted(s)
            };
            LedgerLine::new(t(min), Source::default(), event)
        };
        let merged = |min: i64, id: &str| {
            let mut m = caster_contracts::ledger::MergedEvent::default();
            m.id = id.into();
            LedgerLine::new(t(min), Source::default(), Event::Merged(m))
        };
        let mut ev = Vec::new();
        // Leads of 10, 20, 30, 40 minutes: four slices, too few.
        for (i, lead) in [10, 20, 30, 40].into_iter().enumerate() {
            let id = format!("G1-S{i}");
            ev.push(started(0, &id, i % 2 == 0));
            ev.push(started(5, &id, false));
            ev.push(merged(lead, &id));
        }
        assert_eq!(eta_minutes(&ev, 4, 2), (None, 4));
        ev.push(started(0, "G1-S9", false));
        ev.push(merged(50, "G1-S9"));
        ev.push(merged(500, "G1-S9"));
        ev.push(merged(60, "G2-S1"));
        // The median of 10..50 is 30 minutes; 4 tasks two at a time are two rounds.
        assert_eq!(eta_minutes(&ev, 4, 2), (Some(60), 5));
        assert_eq!(eta_minutes(&ev, 5, 2), (Some(90), 5));
        assert_eq!(eta_minutes(&ev, 5, 0), (Some(150), 5), "no parallel is one at a time");
        let mut q = Quote {
            request: "R3".into(),
            tasks: 22,
            hold_over: 15,
            recorded: true,
            ..Quote::default()
        };
        assert_eq!(q.line(), "R3: 22 tasks, no estimate yet");
        q.eta_min = Some(540);
        q.eta_sample = 20;
        assert_eq!(q.line(), "R3: 22 tasks, ~9 h (from 20 merged slices)");
        assert!(
            q.waits()
                .contains("over quote_hold_over (15); `caster go --request R3`"),
            "{}",
            q.waits()
        );
        assert_eq!(duration_words(0), "1 min");
        assert_eq!(duration_words(4320), "3 days");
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

    /// A team: the Head (`Lead`), `alpha` (`Ana Maria`), `beta` (`Bruno`), `gamma` without a display name.
    fn team() -> ProjectConfig {
        let mut cfg = ProjectConfig::default();
        for (id, name) in [(HEAD, "Lead"), ("alpha", "Ana Maria"), ("beta", "Bruno"), ("gamma", "")] {
            let mut s = caster_contracts::config::SpecialistSection::default();
            s.name = name.into();
            cfg.specialists.insert(id.into(), s);
        }
        cfg
    }

    fn requested(m: Option<RequestMatch>) -> (Vec<String>, String) {
        match m {
            Some(RequestMatch::Request(a)) => {
                assert_eq!(
                    (a.act, a.request.as_deref(), &a.provenance),
                    (ActKind::Request, None, &None)
                );
                (a.to, a.text.unwrap_or_default())
            }
            other => panic!("not a request: {other:?}"),
        }
    }

    /// R-SPEC-05's typed forms: a go or hold word, then a declared specialist's ID or display name and nothing but
    /// a reason; anything else is no act, never a hold or go of all work.
    #[test]
    fn match_specialist_act_reads_only_a_declared_name() {
        let cfg = team();
        let pt = preset("pt-BR");
        let r = |p: &str| match_specialist_act(p, &pt, &cfg).map(|a| (a.act, a.specialist, a.reason, a.provenance));
        let one =
            |kind, id: &str, reason: Option<&str>| Some((kind, Some(id.to_string()), reason.map(str::to_string), None));
        assert_eq!(r("hold Ana Maria"), one(ActKind::Hold, "alpha", None));
        assert_eq!(r("  PAUSA  ana   maria. "), one(ActKind::Hold, "alpha", None));
        assert_eq!(r("pode seguir Bruno"), one(ActKind::Go, "beta", None));
        assert_eq!(r("go gamma: checked"), one(ActKind::Go, "gamma", Some("checked")));
        assert_eq!(
            r("hold alpha --reason off track"),
            one(ActKind::Hold, "alpha", Some("off track"))
        );
        assert_eq!(r("go lead"), one(ActKind::Go, HEAD, None));
        for p in [
            "hold",
            "hold: Ana Maria",
            "hold Ana",
            "hold Ana Maria please",
            "go everyone",
            "go Ana Maria\nnow",
            "/caster:hold alpha",
            "Ana Maria hold",
        ] {
            assert_eq!(r(p), None, "{p:?}");
        }
        // The Head is a specialist only where the config declares it; without specialists nothing reads.
        let mut no_head = team();
        no_head.specialists.remove(HEAD);
        assert_eq!(match_specialist_act("hold head", &pt, &no_head), None);
        assert_eq!(match_specialist_act("hold alpha", &pt, &ProjectConfig::default()), None);
    }

    #[test]
    fn match_request_forms_and_non_forms() {
        let cfg = team();
        let pt = preset("pt-BR");
        let r = |p: &str| match_request(p, &pt, &cfg);
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // `<Name>, <text>` and `<Name>: <text>`, the name by display name only, case and spaces aside.
        assert_eq!(
            requested(r("Ana Maria, split the guide into two chapters")),
            (ids(&["alpha"]), "split the guide into two chapters".to_string())
        );
        assert_eq!(
            requested(r("  bruno:  10:30, the review  ")),
            (ids(&["beta"]), "10:30, the review".into())
        );
        // The text may span lines; the name may not.
        assert_eq!(requested(r("Bruno, first\nthen second")).1, "first\nthen second");
        assert_eq!(r("Bru\nno, first"), None);
        // Two names joined by `e`, each once, in the order named.
        assert_eq!(requested(r("Bruno e Ana Maria, pair on it")).0, ids(&["beta", "alpha"]));
        assert_eq!(requested(r("Bruno E bruno: once")).0, ids(&["beta"]));
        // The team words and `Head` go to the Head; so does its display name.
        for p in [
            "Equipe, plan it",
            "pessoal: plan it",
            "Head, plan it",
            "Lead, plan it",
            "team, plan it",
        ] {
            assert_eq!(requested(r(p)).0, ids(&[HEAD]), "{p}");
        }
        assert_eq!(requested(r("Equipe e Bruno, plan it")).0, ids(&[HEAD, "beta"]));
        // A cancel names a request ID, in its written form.
        for p in ["cancela R12", "Cancela r012.", "cancel R12"] {
            match r(p) {
                Some(RequestMatch::Cancel(a)) => assert_eq!(a.request.as_deref(), Some("R12"), "{p}"),
                other => panic!("{p}: {other:?}"),
            }
        }
        for not in [
            // An ID is no vocative, nor a name that does not resolve, nor a sentence that starts with a name.
            "alpha, split the guide",
            "gamma: anything",
            "Ana, split the guide",
            "Bom dia, tudo bem?",
            "Bruno said: ship it",
            "Bruno e Carla, pair on it",
            "Ana Maria e, pair on it",
            "Bruno, ",
            "Bruno:",
            "Bruno pair on it",
            ", Bruno",
            "",
            // Cancel takes exactly one request ID.
            "cancela",
            "cancela R12 now",
            "cancela 12",
            "cancel, then retry",
            "cancela R0",
            "cancela R12\nnow",
            "/caster:go",
            "Q3: b",
        ] {
            assert_eq!(r(not), None, "{not:?}");
        }
        // A long name part is a sentence, never read every way (which would take the hook's time).
        assert_eq!(r(&format!("{}Bruno: x", "Bruno e ".repeat(20_000))), None);
        // The English locale has `cancel` and `team` only.
        let en = preset("en");
        assert_eq!(match_request("cancela R1", &en, &cfg), None);
        assert_eq!(match_request("Equipe, plan it", &en, &cfg), None);
        assert!(matches!(
            match_request("cancel R1", &en, &cfg),
            Some(RequestMatch::Cancel(_))
        ));
    }

    #[test]
    fn match_request_reads_names_with_e_both_ways() {
        let mut cfg = team();
        let pt = preset("pt-BR");
        let mut s = caster_contracts::config::SpecialistSection::default();
        s.name = "Rosa e Silva".into();
        cfg.specialists.insert("delta".into(), s);
        // A display name that holds ` e ` reads as one name when the halves are no names.
        assert_eq!(
            requested(match_request("Rosa e Silva, go on", &pt, &cfg)).0,
            vec!["delta"]
        );
        // When the halves are names too, the prompt reads two ways and asks nothing.
        let mut s = caster_contracts::config::SpecialistSection::default();
        s.name = "Rosa".into();
        cfg.specialists.insert("epsilon".into(), s);
        let mut s = caster_contracts::config::SpecialistSection::default();
        s.name = "Silva".into();
        cfg.specialists.insert("zeta".into(), s);
        assert_eq!(
            match_request("rosa e silva: go on", &pt, &cfg),
            Some(RequestMatch::Ambiguous(vec![
                vec!["delta".to_string()],
                vec!["epsilon".to_string(), "zeta".to_string()]
            ]))
        );
        // At most two names: three are no form, unless two of them are one display name.
        assert_eq!(match_request("Rosa e Bruno e Lead, go on", &pt, &cfg), None);
        cfg.specialists.remove("epsilon");
        assert_eq!(
            requested(match_request("Rosa e Silva e Bruno, go on", &pt, &cfg)).0,
            vec!["delta", "beta"]
        );
    }
}
