//! The focused orchestrator's conversation (docs/design/app.md §2.4, §3.4, §3.5 and §3.8), and the engine steps'
//! streams of the Agents screen (docs/design/engine.md §9, E4).
//!
//! Every transcript read goes through `caster_claude::feed::FeedFollower`. A project keeps one follower, so an
//! appended delta and an older page share the transcript's sequence numbering; a changed orchestrator or a fixture
//! gets a fresh one. The watcher emits only the focused project's changes. A step's stream
//! (`@ops/engine/steps/<step>.jsonl`, the `stream-json` lines of its runs) is read by a follower of its own, kept per
//! project and step, and named only by a listed step ID ([`listed_step`]).

use crate::ipc::types::FeedAppended;
use crate::projects::{Slot, lock};
use crate::state::AppCore;
use crate::watch::Targets;
use caster_claude::ClaudeHome;
use caster_claude::feed::{FeedDelta, FeedFollower};
use caster_contracts::engine::{StepRecord, StepState};
use caster_contracts::session::{SessionFeed, SessionInfo};
use caster_contracts::{CasterError, ErrorCode};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Items in the first page and in each older page.
pub const PAGE_ITEMS: usize = 100;

struct Following {
    session_id: String,
    follower: FeedFollower,
    last: u64,
}

/// The follower of each project that the Session screen has opened.
#[derive(Default)]
pub struct Cache {
    by: BTreeMap<String, Following>,
}

fn fixture_info(path: &Path) -> SessionInfo {
    let mut info = SessionInfo::default();
    info.session_id = "fixture-orchestrator".into();
    info.short_id = "a3f9c2".into();
    info.name = "main".into();
    info.state = "working".into();
    info.live = true;
    info.transcript = Some(path.to_string_lossy().into_owned());
    info
}

/// The orchestrator selected for a project, from its latest collector round.
pub fn session_info(core: &AppCore, project: &str) -> Result<Option<SessionInfo>, CasterError> {
    let slot = core.require_slot(project)?;
    if let Some(path) = core.launch.feed_from.as_deref() {
        return Ok(Some(fixture_info(path)));
    }
    let snapshot = slot.last().or_else(|| slot.round(false).map(|r| r.snap));
    Ok(snapshot.and_then(|s| caster_claude::orchestrator::pick(&s.sessions, &slot.orchestrator, &slot.repo).cloned()))
}

fn follower(core: &AppCore, project: &str) -> Result<Option<(SessionInfo, FeedFollower)>, CasterError> {
    let Some(info) = session_info(core, project)? else {
        return Ok(None);
    };
    let f = if core.launch.feed_from.is_some() {
        FeedFollower::at(info.transcript.clone().unwrap_or_default())
    } else {
        FeedFollower::for_session(ClaudeHome::locate(&core.user, &core.env), &info)
    };
    Ok(Some((info, f)))
}

fn following<'a>(cache: &'a mut Cache, project: &str, info: &SessionInfo, fresh: FeedFollower) -> &'a mut Following {
    if cache.by.get(project).is_none_or(|f| f.session_id != info.session_id) {
        cache.by.insert(
            project.to_string(),
            Following {
                session_id: info.session_id.clone(),
                follower: fresh,
                last: 0,
            },
        );
    }
    let entry = cache.by.get_mut(project).expect("the follower was inserted");
    entry.follower.set_session(info);
    entry
}

/// `session_feed`: the latest page, or the page before an item's sequence number.
pub fn page(core: &AppCore, project: &str, before: Option<u64>) -> Result<SessionFeed, CasterError> {
    core.require_slot(project)?;
    let next = follower(core, project)?;
    let mut cache = lock(&core.feeds);
    let Some((info, fresh)) = next else {
        cache.by.remove(project);
        return Ok(SessionFeed::default());
    };
    let entry = following(&mut cache, project, &info, fresh);
    let feed = match before {
        Some(seq) => entry.follower.before(seq, PAGE_ITEMS),
        None => entry.follower.latest(PAGE_ITEMS),
    };
    if before.is_none()
        && let Some(last) = feed.items.last()
    {
        entry.last = last.seq;
    }
    Ok(feed)
}

/// The new items since the focused page's last item, or its replacement page.
pub fn delta(core: &AppCore, project: &str) -> Result<FeedDelta, CasterError> {
    core.require_slot(project)?;
    let next = follower(core, project)?;
    let mut cache = lock(&core.feeds);
    let Some((info, fresh)) = next else {
        cache.by.remove(project);
        return Ok(FeedDelta::default());
    };
    let entry = following(&mut cache, project, &info, fresh);
    let d = entry.follower.after(entry.last);
    if let Some(last) = d.feed.items.last() {
        entry.last = last.seq;
    }
    Ok(d)
}

/// Emits a focused project's appended items. A replacement is explicit, so the page drops its old items even when
/// the new transcript's sequence numbers happen to be higher than the old one's.
pub fn poll(core: &AppCore, project: &str) {
    if core.focused().as_deref() != Some(project) {
        return;
    }
    match delta(core, project) {
        Ok(d) if d.replaced || !d.feed.items.is_empty() => {
            if let Some(emit) = core.emitter() {
                emit.feed_appended(&FeedAppended {
                    project: project.to_string(),
                    feed: d.feed,
                    replaced: d.replaced,
                });
            }
        }
        Ok(_) => {}
        Err(e) => core.log_error("session_feed", &e),
    }
}

/// The longest step ID a command takes; nothing longer is looked up.
pub const STEP_ID_MAX: usize = 96;
/// The most step followers kept; past it the cache starts over with the step asked for.
const STEPS_KEPT: usize = 32;

/// The followers of the engine steps' streams the Agents screen opened, keyed by project and step (E4). Each has its
/// own lock: the cache's lock is held only to find or add a follower, never while a stream is read, so one slow
/// stream holds up only the requests for that step.
#[derive(Default)]
pub struct StepCache {
    by: BTreeMap<(String, String), Arc<Mutex<FeedFollower>>>,
}

/// Whether `s` has the shape of a step ID: 1 to [`STEP_ID_MAX`] of `A-Z a-z 0-9 - _ .`, not starting with a dot,
/// and not a Windows device name (`CON`, `NUL`, `COM1`, ... with or without an extension), which would name a device
/// rather than a stream file. A shape is never enough: [`listed_step`] also needs a record of that ID.
fn step_shaped(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= STEP_ID_MAX
        && !s.starts_with('.')
        && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        && !device_name(s)
}

/// Whether the part of `s` before its first dot is a Windows reserved device name, in any case.
fn device_name(s: &str) -> bool {
    let stem = s.split('.').next().unwrap_or_default().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit()
            && stem.as_bytes()[3] != b'0')
}

/// A step argument (docs/design/app.md §3.4 input rules, E4): the project is a slot, the ID has a step's shape and
/// is the `step` of one of the project's step records (`@ops/engine/steps/`). It is never a path: Rust maps a listed
/// ID to its stream. Anything else is `USAGE`, the echoed value clipped. Returns the record and the ops dir.
pub fn listed_step(core: &AppCore, project: &str, step: &str) -> Result<(StepRecord, PathBuf), CasterError> {
    core.require_slot(project)?;
    let shown: String = step.chars().take(STEP_ID_MAX).collect();
    let bad = |why: &str| CasterError::new(ErrorCode::Usage, format!("{shown:?} {why}"));
    if !step_shaped(step) {
        return Err(bad("is not a step ID"));
    }
    let ctx = crate::reads::project_ctx(core, project)?;
    let ops = ctx.project()?.ops_dir.clone();
    let rec = caster_state::engine::read_steps(&ops)
        .into_iter()
        .find(|r| r.step == step)
        .ok_or_else(|| bad("is not a step of this project's engine"))?;
    Ok((rec, ops))
}

/// The feed header of a step: its ID as the name, its state word, live while it runs, and what it waits on.
fn step_info(rec: &StepRecord) -> SessionInfo {
    let mut info = SessionInfo::default();
    if let Some(a) = &rec.agent {
        info.session_id = a.session_id.clone();
        info.short_id = a.session_id.chars().take(8).collect();
    }
    info.name = rec.step.clone();
    info.state = rec.state.as_str().to_string();
    info.live = rec.state == StepState::Running;
    if rec.state == StepState::WaitingOwner {
        info.needs = format!("waiting on {}", rec.questions.join(", "));
    }
    info
}

/// `step_feed`: a listed step's stream (`@ops/engine/steps/<step>.jsonl`) as a feed, read like the orchestrator's
/// transcript: the latest page, or the page before an item's sequence number. A step without a stream (a
/// mechanical step, an agent step not started yet) has an empty page.
pub fn step_page(core: &AppCore, project: &str, step: &str, before: Option<u64>) -> Result<SessionFeed, CasterError> {
    let (rec, ops) = listed_step(core, project, step)?;
    let path = caster_state::engine::stream_path(&ops, &rec.step);
    let follower = {
        let mut cache = lock(&core.steps);
        let key = (project.to_string(), rec.step.clone());
        if !cache.by.contains_key(&key) && cache.by.len() >= STEPS_KEPT {
            cache.by.clear();
        }
        Arc::clone(
            cache
                .by
                .entry(key)
                .or_insert_with(|| Arc::new(Mutex::new(FeedFollower::at(path)))),
        )
    };
    let mut f = lock(&follower);
    f.set_session(&step_info(&rec));
    Ok(match before {
        Some(seq) => f.before(seq, PAGE_ITEMS),
        None => f.latest(PAGE_ITEMS),
    })
}

/// The project's watch targets with the current transcript's parent folder added.
pub fn targets(core: &AppCore, slot: &Slot) -> Option<Targets> {
    let mut t = slot.watch.clone()?;
    t.transcript = session_info(core, &slot.id)
        .ok()
        .flatten()
        .and_then(|s| s.transcript.map(PathBuf::from));
    Some(t)
}

/// Whether one of `paths` is the project's current transcript.
pub fn concerns(core: &AppCore, project: &str, paths: &[PathBuf]) -> bool {
    let Some(transcript) = session_info(core, project).ok().flatten().and_then(|s| s.transcript) else {
        return false;
    };
    let transcript = Path::new(&transcript);
    paths
        .iter()
        .any(|p| p == transcript || caster_op::same_path(p, transcript))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_feed_has_a_live_named_session() {
        let info = fixture_info(Path::new("fixture.jsonl"));
        assert!(info.live);
        assert_eq!((info.name.as_str(), info.short_id.as_str()), ("main", "a3f9c2"));
        assert_eq!(info.transcript.as_deref(), Some("fixture.jsonl"));
    }
}
