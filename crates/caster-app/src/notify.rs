//! Local toast construction and delivery (docs/design/app.md §2.9, §4.7).
//! Q-A1 is unanswered: settings force notifications off, so [`show`] is unreachable in the shipped app.

use crate::state::AppCore;
use caster_contracts::economy::Verdict;
use caster_contracts::state::{Flag, StatusSnapshot};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::Runtime;
use tauri_plugin_notification::NotificationExt;

const RATE_LIMIT: Duration = Duration::from_secs(120);

pub fn plugin<R: Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri_plugin_notification::init()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub title: String,
    pub body: String,
}

/// Facts that entered Needs you since `old`; no answers, messages or transcript text are read here.
pub fn changes(old: &StatusSnapshot, new: &StatusSnapshot) -> Vec<String> {
    let mut facts = Vec::new();
    for q in new.questions.iter().filter(|q| q.is_open()) {
        if !old.questions.iter().any(|before| before.n == q.n && before.is_open()) {
            facts.push(format!("Q{}: {}", q.n, clip(&q.title, 80)));
        }
    }
    for gate in &new.card.owner.gates_waiting {
        if !old.card.owner.gates_waiting.contains(gate) {
            facts.push(format!("gate {gate}"));
        }
    }
    for id in &new.card.owner.protected_waiting {
        if !old.card.owner.protected_waiting.contains(id) {
            facts.push(format!("{id} protected"));
        }
    }
    for session in new.sessions.iter().filter(|s| s.state == "waiting") {
        if !old
            .sessions
            .iter()
            .any(|s| s.session_id == session.session_id && s.state == "waiting")
        {
            facts.push(format!("session {} waiting", session.short_id));
        }
    }
    if new.card.budget.verdict == Verdict::Hold && old.card.budget.verdict != Verdict::Hold {
        facts.push("budget hold".into());
    }
    for slice in new.slices.iter().filter(|s| s.flags.contains(&Flag::Rejected)) {
        if !old
            .slices
            .iter()
            .any(|s| s.id == slice.id && s.flags.contains(&Flag::Rejected))
        {
            facts.push(format!("{} rejected", slice.id));
        }
    }
    facts
}

/// Builds one coalesced toast. The title and every question title are capped at 80 characters.
pub fn toast(project: &str, facts: &[String]) -> Option<Toast> {
    if facts.is_empty() {
        return None;
    }
    let thing = if facts.len() == 1 { "thing needs" } else { "things need" };
    Some(Toast {
        title: clip(&format!("{project}: {} new {thing} you", facts.len()), 80),
        body: facts.join("; "),
    })
}

/// Per-project baselines and toast times. The first snapshot is a baseline, never a notification.
#[derive(Default)]
pub struct Tracker {
    previous: BTreeMap<String, StatusSnapshot>,
    sent: BTreeMap<String, Instant>,
}

impl Tracker {
    pub fn poll(
        &mut self,
        project: &str,
        snapshot: &StatusSnapshot,
        enabled: bool,
        focused: bool,
        now: Instant,
    ) -> Option<Toast> {
        let old = self.previous.insert(project.to_string(), snapshot.clone());
        if !enabled || focused {
            return None;
        }
        let old = old?;
        if self
            .sent
            .get(project)
            .is_some_and(|at| now.duration_since(*at) < RATE_LIMIT)
        {
            return None;
        }
        let toast = toast(project, &changes(&old, snapshot));
        if toast.is_some() {
            self.sent.insert(project.to_string(), now);
        }
        toast
    }

    /// Forgets every project but `open` (§11.4): a round of a project closed since makes no toast, and a project
    /// opened again starts from a new baseline.
    pub fn keep_only(&mut self, open: Option<&str>) {
        self.previous.retain(|id, _| Some(id.as_str()) == open);
        self.sent.retain(|id, _| Some(id.as_str()) == open);
    }
}

/// Shows a toast and opens Needs you when clicked. Only this module calls the notification plugin.
pub fn show<R: Runtime>(app: &tauri::AppHandle<R>, core: &Arc<AppCore>, project: &str, toast: Toast) {
    // Only the open project notifies (§11.4): a toast from a round of a project closed since is dropped.
    if !core.settings().notifications || core.focused().as_deref() != Some(project) {
        return;
    }
    let for_click = app.clone();
    let core_click = core.clone();
    let project = project.to_string();
    let _ = app.notification().on_action(move |_| {
        // Only the open project notifies (§11.4); a toast of a project closed since opens nothing.
        if core_click.focused().as_deref() == Some(project.as_str()) {
            core_click.request_needs();
        }
        crate::window::open_main(&for_click, &core_click);
    });
    let result = app.notification().builder().title(toast.title).body(toast.body).show();
    if let Err(e) = result {
        core.log_error(
            "notification",
            &caster_contracts::CasterError::new(caster_contracts::ErrorCode::Internal, e.to_string()),
        );
    }
}

fn clip(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_contracts::owner::Question;
    use caster_contracts::session::SessionInfo;
    use caster_contracts::state::SliceRow;

    #[test]
    fn app_notifications_are_facts_only() {
        let old = StatusSnapshot::default();
        let mut new = StatusSnapshot::default();
        let mut question = Question::default();
        question.n = 7;
        question.title = "Choose the release scope".into();
        question.question = "private question body".into();
        new.questions.push(question);
        new.card.owner.gates_waiting.push("release-1".into());
        new.card.owner.protected_waiting.push("G2-S6".into());
        let mut session = SessionInfo::default();
        session.session_id = "session-private-id".into();
        session.short_id = "a1b2c3".into();
        session.state = "waiting".into();
        session.transcript = Some("private transcript".into());
        new.sessions.push(session);
        new.card.budget.verdict = Verdict::Hold;
        let mut slice = SliceRow::default();
        slice.id = "G3-S1".into();
        slice.flags = vec![Flag::Rejected];
        slice.title = "private slice title".into();
        new.slices.push(slice);
        let shown = toast("acme-api", &changes(&old, &new)).unwrap();
        assert_eq!(shown.title, "acme-api: 6 new things need you");
        assert_eq!(
            shown.body,
            "Q7: Choose the release scope; gate release-1; G2-S6 protected; session a1b2c3 waiting; budget hold; G3-S1 rejected"
        );
        for forbidden in ["private", "session-private-id"] {
            assert!(!format!("{shown:?}").contains(forbidden));
        }
        assert_eq!(toast("p", &[]), None);
    }

    #[test]
    fn notification_tracker_basics_coalesce_and_rate_limit() {
        let now = Instant::now();
        let mut tracker = Tracker::default();
        let first = StatusSnapshot::default();
        assert!(
            tracker.poll("p", &first, true, false, now).is_none(),
            "no toast at startup"
        );
        let mut second = StatusSnapshot::default();
        second.card.owner.gates_waiting.push("release".into());
        assert!(
            tracker.poll("p", &second, true, true, now).is_none(),
            "none while focused"
        );
        assert!(
            tracker.poll("p", &second, true, false, now).is_none(),
            "the focused snapshot became the baseline"
        );
        let mut third = second.clone();
        third.card.owner.gates_waiting.push("final".into());
        assert!(tracker.poll("p", &third, true, false, now).is_some());
        let mut fourth = third.clone();
        fourth.card.owner.gates_waiting.push("another".into());
        assert!(
            tracker.poll("p", &fourth, true, false, now).is_none(),
            "one per two minutes"
        );
        let mut fifth = fourth.clone();
        fifth.card.owner.gates_waiting.push("later".into());
        assert!(tracker.poll("p", &fifth, true, false, now + RATE_LIMIT).is_some());
    }

    #[test]
    fn notification_tracker_forgets_a_closed_project() {
        let now = Instant::now();
        let mut tracker = Tracker::default();
        let first = StatusSnapshot::default();
        assert!(tracker.poll("p", &first, true, false, now).is_none());
        tracker.keep_only(None);
        let mut second = StatusSnapshot::default();
        second.card.owner.gates_waiting.push("release".into());
        assert!(
            tracker.poll("p", &second, true, false, now + RATE_LIMIT).is_none(),
            "a project opened again starts from a baseline"
        );
        tracker.keep_only(Some("p"));
        let mut third = second.clone();
        third.card.owner.gates_waiting.push("final".into());
        assert!(tracker.poll("p", &third, true, false, now + RATE_LIMIT).is_some());
    }
}
