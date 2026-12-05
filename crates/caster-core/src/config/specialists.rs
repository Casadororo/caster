//! `[specialists]` validation (`CFG030`-`CFG035`, docs/design/specialists.md §9.1) and the glob algebra under it.
//!
//! A config with an error is refused from the trusted copy and the hooks fall back to the built-in defaults, so
//! every rule here leans towards silence: a finding is made only when the globs provably overlap, or provably are
//! not inside what they must be inside. A layout that is fine must never fail.
//!
//! **Overlap** (`CFG030`) of two globs is decided on their expansion, not on a sample: braces `{a,b}` (nested too,
//! at most 64 alternatives) are expanded, a path glob is split on `/`, a segment `**` stands for any number of
//! segments (a trailing one for at least one: `a/**` matches `a/b`, not `a`), and two segments overlap when some
//! string matches both, decided exactly for literals, `*` and `?`. A segment with a character class `[..]`
//! overlaps only an identical segment, and a glob that cannot be expanded overlaps nothing. Paths compare with case
//! ignored on every platform (Windows and macOS fold it, and so does the merge's protection) and a trailing `/`
//! means `/**`. Slice ID globs are one segment, compared the same way but case-sensitively.
//!
//! **Inside** (`CFG033`, `CFG035`) is a structural test that errs towards "inside" for `CFG033` (a class path that
//! the owns globs might cover is not refused) and towards "not inside" for `CFG035` (a produced path is refused
//! only when a foreign owns glob certainly covers it).

use super::finding;
use super::names::fold_name;
use crate::ids::IdGrammar;
use crate::locale;
use caster_contracts::config::{ConfigFinding, FindingLevel, ProjectConfig, SpecialistSection};
use caster_contracts::ledger::Role;
use caster_contracts::{CasterError, ErrorCode};
use regex::Regex;

const MAX_ALTERNATIVES: usize = 64;

/// The roles an engine step runs as, the ones with a `[roles]` entry: the keys `specialists.<id>.models` may name.
pub fn is_engine_role(r: Role) -> bool {
    matches!(
        r,
        Role::Orchestrator
            | Role::Lane
            | Role::Reviewer
            | Role::Fixer
            | Role::BriefWriter
            | Role::Merger
            | Role::Scribe
            | Role::Digest
            | Role::Planner
            | Role::Decider
    )
}

/// A specialist ID: `[a-z][a-z0-9-]{0,31}`.
pub fn is_specialist_id(id: &str) -> bool {
    let b = id.as_bytes();
    (1..=32).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// The specialist whose step a step of `slice` is (docs/design/specialists.md §3.5, §9.2), by the slice ID under
/// the project's `[ids]` grammar: a charter ID (`<TRACK>0`, `<TRACK>0-S<n>`) is the specialist's whose `charter` is
/// that track; any other ID, or a charter ID no specialist charters, is the specialist's with a `slices` glob that
/// matches the whole ID (globs of slice IDs, as `CFG030` compares them). `None` when the project declares no
/// specialist, when `slice` is not an ID of the grammar (or the grammar does not compile), and when no specialist,
/// or more than one, claims it: a slice two specialists claim is nobody's, never the first one's.
pub fn specialist_of<'a>(cfg: &'a ProjectConfig, slice: &str) -> Option<&'a str> {
    if cfg.specialists.is_empty() {
        return None;
    }
    let grammar = IdGrammar::from_cfg(&cfg.ids).ok()?;
    let id = grammar.parse(slice)?;
    let the_one = |hits: Vec<&'a str>| if hits.len() == 1 { hits.first().copied() } else { None };
    if let Some(track) = grammar.charter_track_id(&id.raw) {
        let chartered: Vec<&str> = cfg
            .specialists
            .iter()
            .filter(|(_, s)| s.charter.trim() == track)
            .map(|(k, _)| k.as_str())
            .collect();
        if !chartered.is_empty() {
            return the_one(chartered);
        }
    }
    the_one(
        cfg.specialists
            .iter()
            .filter(|(_, s)| {
                s.slices
                    .iter()
                    .map(|g| g.trim())
                    .any(|g| !g.is_empty() && grammar.glob_match(g, &id))
            })
            .map(|(k, _)| k.as_str())
            .collect(),
    )
}

/// Whether a step of `slice` is a control (`<TRACK>0-C<n>` under the project's `[ids]` grammar, specialists §1.3,
/// §6.3): a baseline rebuilt without the specialist's block, so its contract is the plain one (§9.2). False for an
/// ID outside the grammar, or when the grammar does not compile.
pub fn is_control_slice(cfg: &ProjectConfig, slice: &str) -> bool {
    IdGrammar::from_cfg(&cfg.ids).is_ok_and(|g| g.is_control_id(slice))
}

/// Whether `slice` is a charter ID (`<TRACK>0` or `<TRACK>0-S<n>` under the project's `[ids]` grammar,
/// [`IdGrammar::charter_track_id`]), by its shape alone, whether or not a specialist charters the track: only an owner
/// act opens one (specialists §9.3), so `slice new` and a plan step refuse every such ID, and a specialist chartered
/// later finds no slice on its track that no owner act opened. False for an ID outside the grammar, or when the
/// grammar does not compile.
pub fn is_charter_slice(cfg: &ProjectConfig, slice: &str) -> bool {
    IdGrammar::from_cfg(&cfg.ids).is_ok_and(|g| g.is_charter_id(slice))
}

/// Whether some path matches both path globs, as `CFG030` compares them: intake's routing (specialists §4) refuses a
/// slice that touches paths another specialist owns.
pub fn paths_overlap(a: &str, b: &str) -> bool {
    glob_overlap_paths(a, b)
}

/// Whether every path matching the glob `p` matches one of `globs` (the structural test of `CFG033`); a glob that
/// cannot be expanded says no. Intake's routing (specialists §4) reads a slice's touched paths with it.
pub fn path_inside(globs: &[String], p: &str) -> bool {
    inside_any(globs, p, false)
}

/// Each specialist's hand-off files, `[specialists.<id>] produces` (docs/design/specialists.md §5.2, §7.5), matched
/// as [`super::CharterScope`] matches a path ([`super::PathScope`]: `*` stays in one directory, `**` crosses them, a
/// leading `./` is dropped, case is ignored, and each path is read as Windows reads it), so no spelling of a
/// hand-off file passes for another file. A `\` in a `produces` glob is a `/`, as `CFG035` reads it.
#[derive(Debug, Clone, Default)]
pub struct Handoffs {
    /// Each specialist with hand-off files: its ID, its globs (`/`-separated) and their matcher.
    by: Vec<(String, Vec<String>, super::PathScope)>,
}

impl Handoffs {
    /// The hand-off files of `cfg`. `CONFIG_INVALID` when a `produces` glob does not compile (`CFG009` refuses the
    /// config already); an empty entry names nothing.
    pub fn of(cfg: &ProjectConfig) -> Result<Self, CasterError> {
        let mut by = Vec::new();
        for (id, s) in &cfg.specialists {
            let globs: Vec<String> = s
                .produces
                .iter()
                .map(|p| p.path.trim().replace('\\', "/"))
                .filter(|p| !p.is_empty())
                .collect();
            if globs.is_empty() {
                continue;
            }
            let scope = super::PathScope::new(&globs).map_err(|g| {
                CasterError::new(
                    ErrorCode::ConfigInvalid,
                    format!("specialists.{id}.produces: {g:?} is not a valid glob"),
                )
            })?;
            by.push((id.clone(), globs, scope));
        }
        Ok(Self { by })
    }

    /// The specialists whose `produces` lists `path` (`/` or `\` separated), in ID order. A path that names no
    /// hand-off file as written but has a component that may be an 8.3 short name (`GUIDE~1`, `GEMS~1.TOM`: a `~`
    /// and a digit), which Windows resolves to the long name it stands for, counts for every specialist one of whose
    /// globs it could then name: each such component, and each component with a glob character, read as any name
    /// in its directory (`CFG030`'s glob algebra, case ignored).
    pub fn producers(&self, path: &str) -> Vec<&str> {
        let direct: Vec<&str> = self
            .by
            .iter()
            .filter(|(_, _, scope)| scope.holds(path))
            .map(|(id, _, _)| id.as_str())
            .collect();
        if !direct.is_empty() {
            return direct;
        }
        let read = super::windows_reading(&path.replace('\\', "/"));
        let short = |c: &str| c.as_bytes().windows(2).any(|w| w[0] == b'~' && w[1].is_ascii_digit());
        if !read.split('/').any(short) {
            return Vec::new();
        }
        let alias = read
            .split('/')
            .map(|c| {
                if short(c) || c.contains(['*', '?', '[', ']', '{', '}']) {
                    "*"
                } else {
                    c
                }
            })
            .collect::<Vec<_>>()
            .join("/");
        self.by
            .iter()
            .filter(|(_, globs, _)| globs.iter().any(|g| glob_overlap_paths(g, &alias)))
            .map(|(id, _, _)| id.as_str())
            .collect()
    }
}

/// The paths of `paths` that slice `slice` may not change under `cfg`, the config at the integration head
/// (`FOREIGN_HANDOFF`, docs/design/specialists.md §5.2, §7.5), each `/`-separated and once, in order, with the
/// specialist that produces it: a file another specialist's `produces` lists ([`Handoffs`]), from a slice off that
/// specialist's tracks. A slice is on a specialist's tracks when [`specialist_of`] gives it that specialist (its
/// `slices` globs, its charter track): a consumer never edits the spec it reads its targets from. A file two
/// specialists list is changed by a slice of either (a producer is no consumer), and by no other: a slice of another
/// specialist, the Head's, one of no specialist or one outside the `[ids]` grammar. Empty for a project with no
/// hand-off files.
pub fn foreign_handoffs(
    cfg: &ProjectConfig,
    slice: &str,
    paths: &[String],
) -> Result<Vec<(String, String)>, CasterError> {
    let handoffs = Handoffs::of(cfg)?;
    if handoffs.by.is_empty() {
        return Ok(Vec::new());
    }
    let own = specialist_of(cfg, slice);
    let mut out: Vec<(String, String)> = Vec::new();
    for p in paths {
        let norm = p.replace('\\', "/");
        if out.iter().any(|(n, _)| *n == norm) {
            continue;
        }
        let producers = handoffs.producers(&norm);
        if producers.is_empty() || own.is_some_and(|o| producers.contains(&o)) {
            continue;
        }
        out.push((norm, producers[0].to_string()));
    }
    Ok(out)
}

/// The globs of one specialist that compile.
#[derive(Default)]
struct Usable {
    slices: Vec<String>,
    owns: Vec<String>,
    class_paths: Vec<String>,
    /// An owns entry did not compile: containment cannot be judged.
    owns_broken: bool,
}

/// Pushes the entries of `items` that compile to `dest`; `CFG009` for each that does not.
fn keep(key: &str, items: &[String], dest: &mut Vec<String>, add: &mut dyn FnMut(&str, String, String)) {
    for g in items {
        if g.trim().is_empty() {
            add("CFG009", key.to_string(), "an entry is empty".into());
        } else if let Err(e) = globset::Glob::new(g) {
            add(
                "CFG009",
                key.to_string(),
                format!("{g:?} is not a valid glob: {}", e.kind()),
            );
        } else {
            dest.push(g.trim().to_string());
        }
    }
}

/// The findings `CFG030`-`CFG035` of `[specialists]`, plus `CFG009` for a glob there that does not compile.
pub(super) fn check(p: &ProjectConfig, out: &mut Vec<ConfigFinding>) {
    if p.specialists.is_empty() {
        return;
    }
    let mut add = |id: &str, key: String, msg: String| out.push(finding(id, &key, FindingLevel::Error, msg));
    let grammar = IdGrammar::from_cfg(&p.ids).ok();

    // CFG031: the Head is the one specialist every project that has any must have.
    if !p.specialists.contains_key("head") {
        add(
            "CFG031",
            "specialists".into(),
            "specialists need the Head: add [specialists.head]".into(),
        );
    }

    // Globs that do not compile are CFG009 and stay out of the comparisons below.
    let mut usable: Vec<(&String, Usable)> = Vec::new();
    for (id, s) in &p.specialists {
        let mut u = Usable::default();
        keep(&format!("specialists.{id}.slices"), &s.slices, &mut u.slices, &mut add);
        keep(&format!("specialists.{id}.owns"), &s.owns, &mut u.owns, &mut add);
        u.owns_broken = u.owns.len() != s.owns.len();
        let mut produced = Vec::new();
        for (i, pr) in s.produces.iter().enumerate() {
            keep(
                &format!("specialists.{id}.produces[{i}].path"),
                std::slice::from_ref(&pr.path),
                &mut produced,
                &mut add,
            );
        }
        for (class, c) in &s.classes {
            let key = format!("specialists.{id}.classes.{class}.paths");
            keep(&key, &c.paths, &mut u.class_paths, &mut add);
        }
        usable.push((id, u));
    }

    // CFG030: slices, owns and class paths must not overlap between specialists.
    for (i, (a, ua)) in usable.iter().enumerate() {
        for (b, ub) in &usable[i + 1..] {
            if let Some((x, y)) = first_overlap(&ua.slices, &ub.slices, glob_overlap_ids) {
                add(
                    "CFG030",
                    format!("specialists.{a}.slices"),
                    format!("{x:?} and {y:?} (of {b}) can match the same slice ID"),
                );
            }
            let pa: Vec<String> = ua.owns.iter().chain(&ua.class_paths).cloned().collect();
            let pb: Vec<String> = ub.owns.iter().chain(&ub.class_paths).cloned().collect();
            if let Some((x, y)) = first_overlap(&pa, &pb, glob_overlap_paths) {
                add(
                    "CFG030",
                    format!("specialists.{a}.owns"),
                    format!("{x:?} and {y:?} (of {b}) can match the same path"),
                );
            }
        }
    }

    let act_words = locale::act_words(p);
    let q_shape = Regex::new(r"(?i)^q[0-9]+$").expect("a literal regex compiles");
    let r_shape = Regex::new(r"(?i)^r[0-9]+$").expect("a literal regex compiles");
    let mut seen: Vec<(String, &String)> = Vec::new();
    for (id, s) in &p.specialists {
        let u = &usable
            .iter()
            .find(|(k, _)| *k == id)
            .expect("every specialist was collected")
            .1;

        // CFG032: the ID and the models roles.
        if !is_specialist_id(id) {
            add(
                "CFG032",
                format!("specialists.{id}"),
                format!("{id:?} is not an ID: a lower-case letter, then up to 31 of a-z, 0-9 and -"),
            );
        }
        for role in s.models.keys() {
            if !Role::from_name(role).is_some_and(is_engine_role) {
                add(
                    "CFG032",
                    format!("specialists.{id}.models.{role}"),
                    format!("{role:?} is not an engine role (a [roles] entry: lane, reviewer, fixer, ...)"),
                );
            }
        }

        // CFG031: the charter is `<TRACK>0`, covered by the specialist's own slices.
        charter(id, s, &u.slices, grammar.as_ref(), &mut add);

        // CFG033: class paths inside owns; sample in range.
        for (class, c) in &s.classes {
            for g in c.paths.iter().filter(|g| usable_glob(g)) {
                if !u.owns_broken && !inside_any(&u.owns, g, true) {
                    add(
                        "CFG033",
                        format!("specialists.{id}.classes.{class}.paths"),
                        format!("{g:?} is not inside the specialist's owns"),
                    );
                }
            }
            if !(0.05..=1.0).contains(&c.sample) {
                add(
                    "CFG033",
                    format!("specialists.{id}.classes.{class}.sample"),
                    format!("sample {} is outside 0.05 to 1", c.sample),
                );
            }
        }

        // CFG034: display names.
        let name = s.name.trim();
        if !name.is_empty() {
            let key = format!("specialists.{id}.name");
            let lower = locale::norm_word(name);
            // Duplicates and IDs compare as the engine's prompts replace names (`fold_name`: accents aside too), so
            // one word of a prompt never names two specialists, nor a display name another specialist's ID.
            let folded = fold_name(name);
            if let Some((_, first)) = seen.iter().find(|(n, _)| *n == folded) {
                add("CFG034", key.clone(), format!("{name:?} is also the name of {first}"));
            }
            seen.push((folded.clone(), id));
            if act_words.contains(&lower) {
                add("CFG034", key.clone(), format!("{name:?} is an owner act word"));
            }
            // A request names a specialist by ID first (`caster request`), and `head` is the Head's even undeclared.
            if folded != *id && (folded == crate::owner::HEAD || p.specialists.contains_key(&folded)) {
                add(
                    "CFG034",
                    key.clone(),
                    format!("{name:?} is the ID of another specialist ({folded})"),
                );
            }
            if q_shape.is_match(name) {
                add("CFG034", key, format!("{name:?} has the shape of a question ID (Q<n>)"));
            } else if r_shape.is_match(name) {
                add("CFG034", key, format!("{name:?} has the shape of a request ID (R<n>)"));
            } else if grammar.as_ref().is_some_and(|g| g.is_id(name)) {
                add("CFG034", key, format!("{name:?} has the shape of a slice ID"));
            }
        }

        // CFG035: what it produces.
        for (i, pr) in s.produces.iter().enumerate() {
            let key = format!("specialists.{id}.produces[{i}]");
            for to in &pr.to {
                if !p.specialists.contains_key(to) {
                    add("CFG035", format!("{key}.to"), format!("{to:?} is not a specialist"));
                }
            }
            let path = pr.path.trim();
            if usable_glob(path) {
                for (other, uo) in usable.iter().filter(|(k, _)| *k != id) {
                    if inside_any(&uo.owns, path, false) {
                        add(
                            "CFG035",
                            format!("{key}.path"),
                            format!("{path:?} is inside the owns of {other}: it cannot produce there"),
                        );
                    }
                }
            }
        }
    }
}

fn usable_glob(g: &str) -> bool {
    !g.trim().is_empty() && globset::Glob::new(g).is_ok()
}

/// `CFG031` on the charter of one specialist.
fn charter(
    id: &str,
    s: &SpecialistSection,
    slices: &[String],
    grammar: Option<&IdGrammar>,
    add: &mut dyn FnMut(&str, String, String),
) {
    let key = format!("specialists.{id}.charter");
    let c = s.charter.trim();
    let shaped = c.ends_with('0')
        && !c[..c.len() - 1].ends_with(|ch: char| ch.is_ascii_digit())
        && grammar.is_none_or(|g| Regex::new(&format!("^(?:{})$", g.track_regex())).is_ok_and(|r| r.is_match(c)));
    if !shaped {
        add(
            "CFG031",
            key,
            format!(
                "{:?} is not a charter track: a track of [ids] ending in 0 (<TRACK>0)",
                s.charter
            ),
        );
        return;
    }
    let covered = slices.iter().any(|g| {
        globset::GlobBuilder::new(g)
            .literal_separator(false)
            .build()
            .is_ok_and(|g| g.compile_matcher().is_match(c))
    });
    if !covered {
        add(
            "CFG031",
            key,
            format!("{c:?} is not covered by the specialist's slices"),
        );
    }
}

fn first_overlap<'a>(
    a: &'a [String],
    b: &'a [String],
    overlap: fn(&str, &str) -> bool,
) -> Option<(&'a String, &'a String)> {
    a.iter().find_map(|x| b.iter().find(|y| overlap(x, y)).map(|y| (x, y)))
}

// ---------------------------------------------------------------------------------------------------------------
// The glob algebra.

/// Braces expanded; `None` when they are unbalanced or give more than [`MAX_ALTERNATIVES`].
fn expand_braces(s: &str) -> Option<Vec<String>> {
    let Some(open) = s.find('{') else {
        return Some(vec![s.to_string()]);
    };
    let (mut depth, mut close, mut commas) = (0usize, None, Vec::new());
    for (i, c) in s.char_indices().filter(|(i, _)| *i >= open) {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(i);
                    break;
                }
            }
            ',' if depth == 1 => commas.push(i),
            _ => {}
        }
    }
    let close = close?;
    let (pre, post) = (&s[..open], &s[close + 1..]);
    let mut out = Vec::new();
    let mut start = open + 1;
    for end in commas.into_iter().chain(std::iter::once(close)) {
        for e in expand_braces(&format!("{pre}{}{post}", &s[start..end]))? {
            out.push(e);
            if out.len() > MAX_ALTERNATIVES {
                return None;
            }
        }
        start = end + 1;
    }
    Some(out)
}

/// The segments of a path glob: `\` is `/`, a leading `./` and empty segments go, a trailing `/` adds `**`.
fn segments(g: &str) -> Vec<String> {
    let g = g.trim().replace('\\', "/");
    let dir = g.ends_with('/');
    let mut segs: Vec<String> = g
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .map(str::to_string)
        .collect();
    if dir {
        segs.push("**".into());
    }
    segs
}

fn alternatives(g: &str) -> Option<Vec<Vec<String>>> {
    Some(expand_braces(g)?.iter().map(|a| segments(a)).collect())
}

/// Whether some string matches both one-segment globs (`*`, `?`, literals; a class only equals itself).
fn seg_overlap(a: &str, b: &str) -> bool {
    if a.contains('[') || b.contains('[') {
        return a == b;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (n, m) = (a.len(), b.len());
    let mut f = vec![vec![false; m + 1]; n + 1];
    for i in (0..=n).rev() {
        for j in (0..=m).rev() {
            f[i][j] = if i == n && j == m {
                true
            } else {
                let mut r = false;
                if i < n && a[i] == '*' {
                    r |= f[i + 1][j] || (j < m && f[i][j + 1]);
                }
                if j < m && b[j] == '*' {
                    r |= f[i][j + 1] || (i < n && f[i + 1][j]);
                }
                if i < n && j < m && a[i] != '*' && b[j] != '*' && (a[i] == '?' || b[j] == '?' || a[i] == b[j]) {
                    r |= f[i + 1][j + 1];
                }
                r
            };
        }
    }
    f[0][0]
}

/// Whether some slice ID matches both globs.
pub(crate) fn glob_overlap_ids(a: &str, b: &str) -> bool {
    let (Some(xs), Some(ys)) = (expand_braces(a.trim()), expand_braces(b.trim())) else {
        return false;
    };
    xs.iter().any(|x| ys.iter().any(|y| seg_overlap(x, y)))
}

/// Whether some path matches both globs, case ignored: on Windows and on a case-insensitive macOS volume two globs
/// that differ only in case name the same files, the merge's protection folds case the same way, and one config
/// gets one verdict on every platform.
pub(crate) fn glob_overlap_paths(a: &str, b: &str) -> bool {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let (Some(xs), Some(ys)) = (alternatives(&a), alternatives(&b)) else {
        return false;
    };
    xs.iter().any(|x| ys.iter().any(|y| segs_overlap(x, y)))
}

fn segs_overlap(a: &[String], b: &[String]) -> bool {
    let (n, m) = (a.len(), b.len());
    let dstar = |s: &[String], i: usize| i < s.len() && s[i] == "**";
    let mut f = vec![vec![false; m + 1]; n + 1];
    for i in (0..=n).rev() {
        for j in (0..=m).rev() {
            f[i][j] = if i == n && j == m {
                true
            } else {
                let mut r = false;
                if dstar(a, i) {
                    r = if i == n - 1 {
                        j < m
                    } else {
                        f[i + 1][j] || (j < m && f[i][j + 1])
                    };
                }
                if !r && dstar(b, j) {
                    r = if j == m - 1 {
                        i < n
                    } else {
                        f[i][j + 1] || (i < n && f[i + 1][j])
                    };
                }
                if !r && i < n && j < m && !dstar(a, i) && !dstar(b, j) {
                    r = seg_overlap(&a[i], &b[j]) && f[i + 1][j + 1];
                }
                r
            };
        }
    }
    f[0][0]
}

/// Whether the one-segment glob `o` covers the segment `p`, taking `p` as written: equal, `*`, or a match of `o`
/// on `p`'s text (generous: it may say covered for a `p` with wildcards that `o` only partly covers).
fn seg_covers(o: &str, p: &str) -> bool {
    o == p
        || o == "*"
        || (p.contains(['[', '?']) && o.contains(['*', '?', '[', '{']))
        || globset::Glob::new(o).is_ok_and(|g| g.compile_matcher().is_match(p))
}

/// Whether every path matching `p` matches `o` (`o`'s `**` takes any run of `p`'s segments).
fn segs_cover(o: &[String], p: &[String]) -> bool {
    let (n, m) = (o.len(), p.len());
    let mut f = vec![vec![false; m + 1]; n + 1];
    for i in (0..=n).rev() {
        for j in (0..=m).rev() {
            f[i][j] = if j == m {
                i == n || (o[i] == "**" && i < n - 1 && f[i + 1][j])
            } else if i == n {
                false
            } else if o[i] == "**" {
                i == n - 1 || f[i + 1][j] || f[i][j + 1]
            } else if p[j] == "**" {
                false
            } else {
                seg_covers(&o[i], &p[j]) && f[i + 1][j + 1]
            };
        }
    }
    f[0][0]
}

/// Whether `p` is inside one of the `owns` globs: every expansion of `p` is covered by an expansion of one of
/// them. A glob that cannot be expanded gives `unknown`.
fn inside_any(owns: &[String], p: &str, unknown: bool) -> bool {
    let Some(ps) = alternatives(p) else {
        return unknown;
    };
    let mut os: Vec<Vec<String>> = Vec::new();
    for o in owns {
        match alternatives(o) {
            Some(a) => os.extend(a),
            None => return unknown,
        }
    }
    ps.iter().all(|p| os.iter().any(|o| segs_cover(o, p)))
}
