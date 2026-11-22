//! Commit subjects, trailers and lane branch kinds (architecture §3.4).
//!
//! Subjects are templates for humans and trailers are for machines: [`Conventions::classify`] reads the trailers
//! first and parses the subject only when they are missing (commits made by hand, or before adoption). Each
//! template compiles to a parse regex in which every placeholder is a capture: `{id}` and `{ids}` use the ID
//! grammar, `{track}` its track pattern, `{sha7}` a hex run, `{date}` an ISO date and `{summary}` the rest.

use crate::ids::IdGrammar;
use caster_contracts::config::{CommitsSection, GitSection, LaneBranchGlob, LaneKind, ProjectConfig};
use caster_contracts::ids::SliceId;
use caster_contracts::{CasterError, ErrorCode};
use chrono::{NaiveDate, Utc};
use regex::Regex;

/// The trailer naming a slice (repeated for a brief that covers several).
pub const TRAILER_SLICE: &str = "Caster-Slice";
/// The trailer naming the commit's stage: `brief`, `lane`, `merge` or `owner`.
pub const TRAILER_STAGE: &str = "Caster-Stage";
/// The trailer naming a planned slice (repeated).
pub const TRAILER_PLAN: &str = "Caster-Plan";
/// The trailer naming the merged lane commit.
pub const TRAILER_SOURCE: &str = "Caster-Source";
/// The trailer naming the agent that built the slice (`claude`; a 0.1 merge may name a removed executor).
pub const TRAILER_EXECUTOR: &str = "Caster-Executor";

/// The executor a merge subject names when the commit kind carries none: the primary.
pub const PRIMARY_EXECUTOR: &str = "claude";

/// What a commit is, by its trailers and subject.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommitKind {
    Brief {
        ids: Vec<SliceId>,
    },
    Lane {
        id: SliceId,
    },
    Merge {
        id: SliceId,
        executor: Option<String>,
        source: Option<String>,
    },
    Plan {
        ids: Vec<SliceId>,
    },
    Owner,
    Docs,
    Other,
}

/// The compiled commit templates.
#[derive(Debug, Clone)]
pub struct Conventions {
    grammar: IdGrammar,
    brief: Template,
    lane: Template,
    merge: Template,
    plan: Template,
    owner: Template,
    legacy_direct: bool,
    lane_globs: Vec<(globset::GlobMatcher, LaneKind)>,
}

impl Conventions {
    /// Compiles `[commits]` with the ID grammar. A template with an unknown placeholder, an unbalanced brace, or
    /// without the placeholder its kind needs (`{id}` for lane and merge, `{ids}` or `{id}` for brief, `{track}`,
    /// `{ids}` or `{id}` for plan) is `CONFIG_INVALID`, naming the key. Lane branches are recognised by the
    /// default `git.lane_branch_globs`; [`Conventions::with_lane_branches`] or [`Conventions::from_project`] set
    /// the project's.
    pub fn from_cfg(c: &CommitsSection, g: &IdGrammar) -> Result<Self, CasterError> {
        let brief = Template::compile("commits.brief", &c.brief, g, &[&[Ph::Ids, Ph::Id]])?;
        let lane = Template::compile("commits.lane", &c.lane, g, &[&[Ph::Id]])?;
        let merge = Template::compile("commits.merge", &c.merge, g, &[&[Ph::Id]])?;
        let plan = Template::compile("commits.plan", &c.plan, g, &[&[Ph::Track, Ph::Ids, Ph::Id]])?;
        let owner = Template::compile("commits.owner", &c.owner, g, &[])?;
        let lane_globs = compile_lane_globs(&GitSection::default().lane_branch_globs)?;
        Ok(Self {
            grammar: g.clone(),
            brief,
            lane,
            merge,
            plan,
            owner,
            legacy_direct: c.legacy_direct,
            lane_globs,
        })
    }

    /// The conventions of a whole project: `[ids]`, `[commits]` and `git.lane_branch_globs`.
    pub fn from_project(p: &ProjectConfig) -> Result<Self, CasterError> {
        let g = IdGrammar::from_cfg(&p.ids)?;
        Self::from_cfg(&p.commits, &g)?.with_lane_branches(&p.git.lane_branch_globs)
    }

    /// Replaces the lane branch globs (`git.lane_branch_globs`). An invalid glob is `CONFIG_INVALID`.
    pub fn with_lane_branches(mut self, globs: &[LaneBranchGlob]) -> Result<Self, CasterError> {
        self.lane_globs = compile_lane_globs(globs)?;
        Ok(self)
    }

    /// The ID grammar the templates were compiled with.
    pub fn grammar(&self) -> &IdGrammar {
        &self.grammar
    }

    /// `commits.legacy_direct`: a bare `<ID>: ...` commit on the integration branch counts as merged. The
    /// classification itself does not know the branch, so such a commit classifies as [`CommitKind::Lane`] and
    /// the stage derivation applies this flag.
    pub fn legacy_direct(&self) -> bool {
        self.legacy_direct
    }

    /// Trailers first, then the subject templates (merge, brief, plan, owner, lane, in that order), then a
    /// `docs:` subject. IDs are grammar candidates: consumers check them against the known set.
    pub fn classify(&self, subject: &str, trailers: &[(String, String)]) -> CommitKind {
        if let Some(kind) = self.by_trailers(trailers) {
            return kind;
        }
        let subject = subject.lines().next().unwrap_or("").trim();
        if let Some(c) = self.merge.rx.captures(subject)
            && let Some(id) = c.name("id").and_then(|m| self.grammar.parse(m.as_str()))
        {
            let text = |name: &str| {
                c.name(name)
                    .map(|m| m.as_str().trim().to_string())
                    .filter(|s| !s.is_empty())
            };
            return CommitKind::Merge {
                id,
                executor: text("executor"),
                source: text("sha7"),
            };
        }
        if let Some(c) = self.brief.rx.captures(subject) {
            let ids = self.captured_ids(&c);
            if !ids.is_empty() {
                return CommitKind::Brief { ids };
            }
        }
        if let Some(c) = self.plan.rx.captures(subject) {
            let mut ids = self.captured_ids(&c);
            if ids.is_empty()
                && let Some(track) = c.name("track").map(|m| m.as_str())
            {
                ids = self
                    .grammar
                    .find_all(subject)
                    .into_iter()
                    .filter_map(|t| self.grammar.parse(t))
                    .filter(|id| id.track == track)
                    .fold(Vec::new(), push_unique);
            }
            if !ids.is_empty() {
                return CommitKind::Plan { ids };
            }
        }
        if self.owner.rx.is_match(subject) {
            return CommitKind::Owner;
        }
        if let Some(c) = self.lane.rx.captures(subject)
            && let Some(id) = c.name("id").and_then(|m| self.grammar.parse(m.as_str()))
        {
            return CommitKind::Lane { id };
        }
        if is_docs_subject(subject) {
            return CommitKind::Docs;
        }
        CommitKind::Other
    }

    /// The subject of a commit of this kind, dated today (UTC) for `{date}`. `sha7` fills `{sha7}`; without it a
    /// merge uses its source's first seven characters.
    pub fn subject(&self, kind: &CommitKind, summary: &str, sha7: Option<&str>) -> String {
        self.subject_at(kind, summary, sha7, Utc::now().date_naive())
    }

    /// [`Conventions::subject`] with a fixed date.
    pub fn subject_at(&self, kind: &CommitKind, summary: &str, sha7: Option<&str>, date: NaiveDate) -> String {
        let summary = summary.lines().next().unwrap_or("").trim();
        let (t, ids, executor, source): (&Template, Vec<&SliceId>, Option<&str>, Option<&str>) = match kind {
            CommitKind::Brief { ids } => (&self.brief, ids.iter().collect(), None, None),
            CommitKind::Lane { id } => (&self.lane, vec![id], None, None),
            CommitKind::Merge { id, executor, source } => (
                &self.merge,
                vec![id],
                Some(executor.as_deref().unwrap_or(PRIMARY_EXECUTOR)),
                source.as_deref(),
            ),
            CommitKind::Plan { ids } => (&self.plan, ids.iter().collect(), None, None),
            CommitKind::Owner => (&self.owner, Vec::new(), None, None),
            CommitKind::Docs | CommitKind::Other => return summary.to_string(),
        };
        let sha = sha7
            .or(source)
            .map(|s| s.trim().chars().take(7).collect::<String>())
            .unwrap_or_default();
        let joined = ids.iter().map(|i| i.raw.as_str()).collect::<Vec<_>>().join(", ");
        let date = date.format("%Y-%m-%d").to_string();
        t.render(|ph| match ph {
            Ph::Id => ids.first().map(|i| i.raw.clone()).unwrap_or_default(),
            Ph::Ids => joined.clone(),
            Ph::Summary => summary.to_string(),
            Ph::Executor => executor.unwrap_or("").to_string(),
            Ph::Sha7 => sha.clone(),
            Ph::Date => date.clone(),
            Ph::Track => ids.first().map(|i| i.track.clone()).unwrap_or_default(),
        })
    }

    /// The trailers caster writes for a commit of this kind (architecture §3.4).
    pub fn trailers(&self, kind: &CommitKind) -> Vec<(String, String)> {
        let pair = |k: &str, v: &str| (k.to_string(), v.to_string());
        match kind {
            CommitKind::Brief { ids } => {
                let mut out: Vec<_> = ids.iter().map(|i| pair(TRAILER_SLICE, &i.raw)).collect();
                out.push(pair(TRAILER_STAGE, "brief"));
                out
            }
            CommitKind::Lane { id } => vec![pair(TRAILER_SLICE, &id.raw), pair(TRAILER_STAGE, "lane")],
            CommitKind::Merge { id, executor, source } => {
                let mut out = vec![pair(TRAILER_SLICE, &id.raw), pair(TRAILER_STAGE, "merge")];
                if let Some(s) = source.as_deref().filter(|s| !s.trim().is_empty()) {
                    out.push(pair(TRAILER_SOURCE, s.trim()));
                }
                if let Some(e) = executor.as_deref().filter(|e| !e.trim().is_empty()) {
                    out.push(pair(TRAILER_EXECUTOR, e.trim()));
                }
                out
            }
            CommitKind::Plan { ids } => ids.iter().map(|i| pair(TRAILER_PLAN, &i.raw)).collect(),
            CommitKind::Owner => vec![pair(TRAILER_STAGE, "owner")],
            CommitKind::Docs | CommitKind::Other => Vec::new(),
        }
    }

    /// The lane kind of a branch, by `git.lane_branch_globs` (first match). `refs/heads/` is ignored.
    pub fn lane_kind(&self, branch: &str) -> Option<LaneKind> {
        let b = branch.trim();
        let b = b.strip_prefix("refs/heads/").unwrap_or(b);
        if b.is_empty() {
            return None;
        }
        self.lane_globs.iter().find(|(m, _)| m.is_match(b)).map(|(_, k)| *k)
    }

    fn by_trailers(&self, trailers: &[(String, String)]) -> Option<CommitKind> {
        let values = |key: &str| -> Vec<&str> {
            trailers
                .iter()
                .filter(|(k, _)| k.trim().eq_ignore_ascii_case(key))
                .map(|(_, v)| v.trim())
                .filter(|v| !v.is_empty())
                .collect()
        };
        let ids = |key: &str| -> Vec<SliceId> {
            values(key)
                .into_iter()
                .filter_map(|v| self.grammar.parse(v))
                .fold(Vec::new(), push_unique)
        };
        let stage = values(TRAILER_STAGE).last().map(|s| s.to_ascii_lowercase());
        let slices = ids(TRAILER_SLICE);
        match stage.as_deref() {
            Some("brief") if !slices.is_empty() => return Some(CommitKind::Brief { ids: slices }),
            Some("lane") if !slices.is_empty() => {
                return Some(CommitKind::Lane { id: slices[0].clone() });
            }
            Some("merge") if !slices.is_empty() => {
                let one = |key: &str| values(key).last().map(|s| (*s).to_string());
                return Some(CommitKind::Merge {
                    id: slices[0].clone(),
                    executor: one(TRAILER_EXECUTOR),
                    source: one(TRAILER_SOURCE),
                });
            }
            Some("owner") => return Some(CommitKind::Owner),
            Some("docs") => return Some(CommitKind::Docs),
            _ => {}
        }
        let planned = ids(TRAILER_PLAN);
        if !planned.is_empty() {
            return Some(CommitKind::Plan { ids: planned });
        }
        None
    }

    /// The IDs of an `{ids}` or `{id}` capture, in order, once each.
    fn captured_ids(&self, c: &regex::Captures<'_>) -> Vec<SliceId> {
        let raw = c.name("ids").or_else(|| c.name("id")).map(|m| m.as_str()).unwrap_or("");
        raw.split(',')
            .filter_map(|t| self.grammar.parse(t.trim()))
            .fold(Vec::new(), push_unique)
    }
}

fn push_unique(mut v: Vec<SliceId>, id: SliceId) -> Vec<SliceId> {
    if !v.iter().any(|x| x.raw == id.raw) {
        v.push(id);
    }
    v
}

/// `docs: ...`, `Docs(scope): ...`.
fn is_docs_subject(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower
        .strip_prefix("docs")
        .is_some_and(|rest| rest.starts_with(':') || rest.starts_with('('))
}

fn compile_lane_globs(globs: &[LaneBranchGlob]) -> Result<Vec<(globset::GlobMatcher, LaneKind)>, CasterError> {
    globs
        .iter()
        .map(|g| {
            let glob = g.glob.trim();
            if glob.is_empty() {
                return Err(invalid("git.lane_branch_globs", "a glob is empty"));
            }
            globset::Glob::new(glob)
                .map(|x| (x.compile_matcher(), g.kind))
                .map_err(|e| {
                    invalid(
                        "git.lane_branch_globs",
                        &format!("{glob:?} is not a valid glob: {}", e.kind()),
                    )
                })
        })
        .collect()
}

fn invalid(key: &str, msg: &str) -> CasterError {
    CasterError::new(ErrorCode::ConfigInvalid, format!("{key}: {msg}"))
        .with_run(&format!("caster config explain {key}"))
}

// ---------------------------------------------------------------------------------------------------------------
// Templates.

/// A template placeholder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ph {
    Id,
    Ids,
    Summary,
    Executor,
    Sha7,
    Date,
    Track,
}

impl Ph {
    fn from_name(s: &str) -> Option<Self> {
        Some(match s {
            "id" => Self::Id,
            "ids" => Self::Ids,
            "summary" => Self::Summary,
            "executor" => Self::Executor,
            "sha7" => Self::Sha7,
            "date" => Self::Date,
            "track" => Self::Track,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Self::Id => "id",
            Self::Ids => "ids",
            Self::Summary => "summary",
            Self::Executor => "executor",
            Self::Sha7 => "sha7",
            Self::Date => "date",
            Self::Track => "track",
        }
    }

    /// Placeholders that may render empty: the whitespace next to them is optional when parsing.
    fn optional(self) -> bool {
        matches!(self, Self::Executor | Self::Sha7)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Seg {
    Lit(String),
    Ph(Ph),
}

#[derive(Debug, Clone)]
struct Template {
    segs: Vec<Seg>,
    rx: Regex,
}

impl Template {
    /// Parses and compiles `src`. Each group of `needs` lists alternatives the template must contain one of.
    fn compile(key: &str, src: &str, g: &IdGrammar, needs: &[&[Ph]]) -> Result<Self, CasterError> {
        if src.trim().is_empty() {
            return Err(invalid(key, "must not be empty"));
        }
        if src.contains('\n') || src.contains('\r') {
            return Err(invalid(key, "a subject is one line"));
        }
        let segs = parse_template(src).map_err(|m| invalid(key, &m))?;
        for group in needs {
            if !group.iter().any(|p| segs.contains(&Seg::Ph(*p))) {
                let names: Vec<String> = group.iter().map(|p| format!("{{{}}}", p.name())).collect();
                return Err(invalid(key, &format!("must contain {}", names.join(" or "))));
            }
        }
        let id = g.id_regex();
        let mut rx = String::from("^");
        let mut seen: Vec<Ph> = Vec::new();
        for (i, seg) in segs.iter().enumerate() {
            match seg {
                Seg::Lit(text) => {
                    let after_opt = i > 0 && matches!(segs[i - 1], Seg::Ph(p) if p.optional());
                    let before_opt = matches!(segs.get(i + 1), Some(Seg::Ph(p)) if p.optional());
                    rx.push_str(&literal_rx(text, after_opt, before_opt));
                }
                Seg::Ph(p) => {
                    let body = match p {
                        Ph::Id => format!("(?:{id})"),
                        Ph::Ids => format!(r"(?:{id})(?:\s*,\s*(?:{id}))*"),
                        Ph::Summary => ".*".to_string(),
                        Ph::Executor => r"[^\s()\[\]]*".to_string(),
                        Ph::Sha7 => "[0-9A-Fa-f]*".to_string(),
                        Ph::Date => r"[0-9]{4}-[0-9]{2}-[0-9]{2}".to_string(),
                        Ph::Track => format!("(?:{})", g.track_regex()),
                    };
                    if seen.contains(p) {
                        rx.push_str(&format!("(?:{body})"));
                    } else {
                        seen.push(*p);
                        rx.push_str(&format!("(?P<{}>{body})", p.name()));
                    }
                }
            }
        }
        rx.push('$');
        let rx = Regex::new(&rx).map_err(|e| {
            let detail = e.to_string();
            invalid(
                key,
                &format!("does not compile: {}", detail.lines().last().unwrap_or("").trim()),
            )
        })?;
        Ok(Self { segs, rx })
    }

    /// Renders the template. An empty value for a placeholder that may be empty drops one adjacent space, so
    /// `({executor} {sha7})` without a sha renders `(claude)`.
    fn render(&self, value: impl Fn(Ph) -> String) -> String {
        let mut out = String::new();
        let mut drop_next_space = false;
        for seg in &self.segs {
            match seg {
                Seg::Lit(text) => {
                    let text = if drop_next_space {
                        text.strip_prefix(' ').unwrap_or(text)
                    } else {
                        text.as_str()
                    };
                    out.push_str(text);
                    drop_next_space = false;
                }
                Seg::Ph(p) => {
                    let v = value(*p);
                    if v.is_empty() && p.optional() {
                        if out.ends_with(' ') {
                            out.pop();
                        } else {
                            drop_next_space = true;
                        }
                    }
                    out.push_str(&v);
                }
            }
        }
        out
    }
}

/// A literal run: escaped, with each whitespace run matching any whitespace (or none, when it borders a
/// placeholder that may be empty).
fn literal_rx(text: &str, after_opt: bool, before_opt: bool) -> String {
    let mut out = String::new();
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c.is_whitespace() {
            while chars.peek().is_some_and(|(_, n)| n.is_whitespace()) {
                chars.next();
            }
            let at_start = i == 0;
            let at_end = chars.peek().is_none();
            let optional = (at_start && after_opt) || (at_end && before_opt);
            out.push_str(if optional { r"\s*" } else { r"\s+" });
        } else {
            out.push_str(&regex::escape(&c.to_string()));
        }
    }
    out
}

fn parse_template(src: &str) -> Result<Vec<Seg>, String> {
    let mut segs = Vec::new();
    let mut rest = src;
    while let Some(open) = rest.find(['{', '}']) {
        if rest[open..].starts_with('}') {
            return Err(format!("unbalanced '}}' in {src:?}"));
        }
        if open > 0 {
            segs.push(Seg::Lit(rest[..open].to_string()));
        }
        let after = &rest[open + 1..];
        let close = after.find('}').ok_or_else(|| format!("unclosed '{{' in {src:?}"))?;
        let name = after[..close].trim();
        let ph = Ph::from_name(name).ok_or_else(|| {
            format!(
                "unknown placeholder {{{name}}}; the placeholders are {{id}}, {{ids}}, {{summary}}, {{executor}}, \
                 {{sha7}}, {{date}} and {{track}}"
            )
        })?;
        if let Some(Seg::Ph(_)) = segs.last() {
            return Err(format!(
                "{{{name}}} follows another placeholder directly in {src:?}; put a literal between them"
            ));
        }
        segs.push(Seg::Ph(ph));
        rest = &after[close + 1..];
    }
    if !rest.is_empty() {
        segs.push(Seg::Lit(rest.to_string()));
    }
    Ok(segs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_contracts::config::IdsSection;

    fn conv() -> Conventions {
        Conventions::from_cfg(&CommitsSection::default(), &IdGrammar::default()).unwrap()
    }

    fn id(s: &str) -> SliceId {
        IdGrammar::default().parse(s).unwrap()
    }

    fn t(k: &str, v: &str) -> (String, String) {
        (k.to_string(), v.to_string())
    }

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 1).unwrap()
    }

    #[test]
    fn subjects_round_trip_through_classify() {
        let c = conv();
        let kinds = [
            CommitKind::Brief {
                ids: vec![id("G1-S2"), id("G1-S3")],
            },
            CommitKind::Lane { id: id("G1-S2") },
            CommitKind::Merge {
                id: id("G1-S2"),
                executor: Some("kimi".into()),
                source: Some("9c1e2d4".into()),
            },
            CommitKind::Owner,
        ];
        for k in kinds {
            let s = c.subject_at(&k, "Parse the config file", None, day());
            assert_eq!(c.classify(&s, &[]), k, "{s}");
        }
        let brief = CommitKind::Brief {
            ids: vec![id("G1-S2"), id("G1-S3")],
        };
        assert_eq!(c.subject_at(&brief, "x", None, day()), "Brief G1-S2, G1-S3: x");
        assert_eq!(
            c.subject_at(&CommitKind::Owner, "sign-off", None, day()),
            "Owner 2026-11-01: sign-off"
        );
    }

    #[test]
    fn merge_subject_without_executor_or_sha() {
        let c = conv();
        let k = CommitKind::Merge {
            id: id("G1-S2"),
            executor: None,
            source: None,
        };
        let s = c.subject_at(&k, "done", None, day());
        assert_eq!(s, "G1-S2 merged (claude): done");
        assert_eq!(
            c.classify(&s, &[]),
            CommitKind::Merge {
                id: id("G1-S2"),
                executor: Some("claude".into()),
                source: None,
            }
        );
        let s = c.subject_at(&k, "done", Some("9c1e2d4aa"), day());
        assert_eq!(s, "G1-S2 merged (claude 9c1e2d4): done");
    }

    #[test]
    fn plan_subject_names_its_track() {
        let c = conv();
        let k = CommitKind::Plan { ids: vec![id("G2")] };
        let s = c.subject_at(&k, "four slices", None, day());
        assert_eq!(s, "Plan G2: four slices");
        assert_eq!(c.classify(&s, &[]), k);
        assert_eq!(
            c.classify("Plan G2: G2-S1 and G2-S2 then G3-S1", &[]),
            CommitKind::Plan {
                ids: vec![id("G2"), id("G2-S1"), id("G2-S2")]
            }
        );
    }

    #[test]
    fn trailers_win_over_the_subject() {
        let c = conv();
        let lane = CommitKind::Lane { id: id("G1-S2") };
        assert_eq!(
            c.trailers(&lane),
            vec![t("Caster-Slice", "G1-S2"), t("Caster-Stage", "lane")]
        );
        // A hand-written subject that looks like a merge, with lane trailers: the trailers decide.
        assert_eq!(c.classify("G1-S2 merged (claude 1234567): x", &c.trailers(&lane)), lane);
        let merge = CommitKind::Merge {
            id: id("G1-S2"),
            executor: Some("kimi".into()),
            source: Some("9c1e2d4".into()),
        };
        let tr = c.trailers(&merge);
        assert_eq!(
            tr,
            vec![
                t("Caster-Slice", "G1-S2"),
                t("Caster-Stage", "merge"),
                t("Caster-Source", "9c1e2d4"),
                t("Caster-Executor", "kimi")
            ]
        );
        assert_eq!(c.classify("anything", &tr), merge);
        let lower: Vec<_> = tr.iter().map(|(k, v)| (k.to_lowercase(), v.clone())).collect();
        assert_eq!(c.classify("anything", &lower), merge, "trailer keys ignore case");
        let plan = CommitKind::Plan {
            ids: vec![id("G4-S1"), id("G4-S2")],
        };
        assert_eq!(c.classify("Plan the next track", &c.trailers(&plan)), plan);
        assert_eq!(c.classify("x", &c.trailers(&CommitKind::Owner)), CommitKind::Owner);
        // A stage without a slice falls back to the subject.
        assert_eq!(
            c.classify("G7-S1: work", &[t("Caster-Stage", "lane")]),
            CommitKind::Lane { id: id("G7-S1") }
        );
    }

    #[test]
    fn other_and_docs_subjects() {
        let c = conv();
        assert_eq!(c.classify("docs: fix a typo", &[]), CommitKind::Docs);
        assert_eq!(c.classify("Docs(readme): wording", &[]), CommitKind::Docs);
        assert_eq!(c.classify("Fix the build", &[]), CommitKind::Other);
        assert_eq!(c.classify("lowercase-id: nope", &[]), CommitKind::Other);
        assert_eq!(c.subject(&CommitKind::Other, "plain\nsecond line", None), "plain");
        assert!(c.trailers(&CommitKind::Other).is_empty());
    }

    #[test]
    fn custom_templates_and_grammar() {
        let mut ids = IdsSection::default();
        ids.separator = "::".into();
        ids.step_required = true;
        let g = IdGrammar::from_cfg(&ids).unwrap();
        let mut cs = CommitsSection::default();
        cs.lane = "[{id}] {summary}".into();
        cs.merge = "Merge {id} from {executor}/{sha7} - {summary}".into();
        let c = Conventions::from_cfg(&cs, &g).unwrap();
        let sid = g.parse("AB12::X3").unwrap();
        let lane = CommitKind::Lane { id: sid.clone() };
        let s = c.subject_at(&lane, "work", None, day());
        assert_eq!(s, "[AB12::X3] work");
        assert_eq!(c.classify(&s, &[]), lane);
        let merge = CommitKind::Merge {
            id: sid,
            executor: Some("kimi".into()),
            source: Some("abcdef0".into()),
        };
        let s = c.subject_at(&merge, "done", None, day());
        assert_eq!(s, "Merge AB12::X3 from kimi/abcdef0 - done");
        assert_eq!(c.classify(&s, &[]), merge);
        assert_eq!(
            c.classify("[AB12] work", &[]),
            CommitKind::Other,
            "the step is required"
        );
    }

    #[test]
    fn bad_templates_are_config_invalid() {
        let g = IdGrammar::default();
        let cases = [
            ("lane", "{summary}"),
            ("lane", "{id}: {sumary}"),
            ("lane", "{id: x"),
            ("lane", "id}: x"),
            ("merge", "merged {summary}"),
            ("brief", "Brief: {summary}"),
            ("plan", "Plan: {summary}"),
            ("lane", "{id}{summary}"),
            ("owner", ""),
        ];
        for (key, tmpl) in cases {
            let mut cs = CommitsSection::default();
            match key {
                "lane" => cs.lane = tmpl.into(),
                "merge" => cs.merge = tmpl.into(),
                "brief" => cs.brief = tmpl.into(),
                "plan" => cs.plan = tmpl.into(),
                _ => cs.owner = tmpl.into(),
            }
            let e = Conventions::from_cfg(&cs, &g).unwrap_err();
            assert_eq!(e.code, ErrorCode::ConfigInvalid, "{tmpl}");
            assert!(e.message.starts_with(&format!("commits.{key}:")), "{}", e.message);
        }
    }

    #[test]
    fn lane_kinds_by_branch_glob() {
        let c = conv();
        assert_eq!(c.lane_kind("worktree-agent-a1b2"), Some(LaneKind::Agent));
        assert_eq!(c.lane_kind("refs/heads/worktree-wf_42"), Some(LaneKind::Workflow));
        assert_eq!(c.lane_kind("main"), None);
        assert_eq!(c.lane_kind(""), None);
        let c = c
            .with_lane_branches(&[LaneBranchGlob::new("lane/*", LaneKind::Agent)])
            .unwrap();
        assert_eq!(c.lane_kind("lane/G1-S2"), Some(LaneKind::Agent));
        assert_eq!(c.lane_kind("worktree-agent-a1b2"), None);
        let e = conv()
            .with_lane_branches(&[LaneBranchGlob::new("a[", LaneKind::Agent)])
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::ConfigInvalid);
        let p = ProjectConfig::default();
        assert_eq!(
            Conventions::from_project(&p).unwrap().lane_kind("worktree-agent-x"),
            Some(LaneKind::Agent)
        );
    }
}
