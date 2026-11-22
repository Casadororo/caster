//! The engine steps' streams of the Agents screen (docs/design/engine.md §9, E4).
//!
//! A step's stream (`@ops/engine/steps/<step>.jsonl`, the `stream-json` lines of its runs) is read through
//! `caster_claude::feed::FeedFollower`, one follower per project and step, and named only by a listed step ID
//! ([`listed_step`]). The orchestrator's transcript follower left with its session in E5a (docs/design/engine.md
//! §11).

use crate::projects::lock;
use crate::state::AppCore;
use caster_claude::feed::FeedFollower;
use caster_contracts::engine::{StepRecord, StepState};
use caster_contracts::session::{SessionFeed, SessionInfo};
use caster_contracts::{CasterError, ErrorCode};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Items in the first page and in each older page.
pub const PAGE_ITEMS: usize = 100;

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
