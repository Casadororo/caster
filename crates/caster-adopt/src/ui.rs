//! The text forms of this crate's outputs, and the `y` answer on a terminal that applies a plan without `--yes`
//! (architecture §16: "It prints the plan as unified diffs and writes only after `--yes`, or a `y` answer on a
//! TTY").

use caster_contracts::adopt::{TxnAction, TxnPlan, TxnResult, TxnStep, TxnSummary};
use caster_op::{Ctx, Format, RenderOpts};
use std::io::{BufRead, Write};

/// Whether this invocation may ask the owner a question: both terminals, text output, no plan mode.
pub(crate) fn interactive(ctx: &Ctx) -> bool {
    ctx.env.stdin_tty
        && ctx.env.stdout_tty
        && !ctx.opts.json
        && ctx.opts.format == Format::Text
        && !ctx.opts.plan
        && ctx.env.agent_markers.is_empty()
}

/// Whether to apply a plan: `--yes`, or a `y` typed on the terminal after the plan was shown. Never under
/// `--plan`, and never for an empty plan.
pub(crate) fn confirmed(ctx: &Ctx, plan: &TxnPlan, question: &str) -> bool {
    if plan.steps.iter().all(is_refused) {
        return false;
    }
    let mut text = String::new();
    plan_text(plan, &mut text, true);
    confirmed_text(ctx, &text, question)
}

/// Whether to go ahead with what `text` shows: `--yes`, or a `y` typed on the terminal after it. Never under
/// `--plan`.
pub(crate) fn confirmed_text(ctx: &Ctx, text: &str, question: &str) -> bool {
    if ctx.opts.plan {
        return false;
    }
    if ctx.opts.yes {
        return true;
    }
    if !interactive(ctx) {
        return false;
    }
    let mut err = std::io::stderr().lock();
    let _ = write!(err, "{text}{question} [y/N] ");
    let _ = err.flush();
    drop(err);
    ask_line().is_some_and(|a| matches!(a.trim(), "y" | "Y" | "yes" | "Yes"))
}

/// One line typed on stdin, without its line ending; `None` at end of input.
pub(crate) fn ask_line() -> Option<String> {
    let mut line = String::new();
    match std::io::stdin().lock().read_line(&mut line) {
        Ok(0) | Err(_) => None,
        Ok(_) => Some(line.trim_end_matches(['\r', '\n']).to_string()),
    }
}

/// Asks one question on the terminal and returns the trimmed answer (empty when none).
pub(crate) fn ask(question: &str) -> String {
    let mut err = std::io::stderr().lock();
    let _ = write!(err, "{question} ");
    let _ = err.flush();
    drop(err);
    ask_line().map(|s| s.trim().to_string()).unwrap_or_default()
}

/// A `y` typed on the terminal after a question (no plan shown).
pub(crate) fn yes(question: &str) -> bool {
    matches!(ask(&format!("{question} [y/N]")).as_str(), "y" | "Y" | "yes" | "Yes")
}

/// A step the plan shows but nothing will apply: a refusal, or a file left in place.
pub(crate) fn is_refused(s: &TxnStep) -> bool {
    s.diff.starts_with("refused:")
}

fn verb(a: TxnAction) -> &'static str {
    match a {
        TxnAction::Create => "create",
        TxnAction::Replace => "replace",
        TxnAction::Merge => "merge",
        TxnAction::JsonMerge => "json-merge",
        TxnAction::GitConfig => "git-config",
        TxnAction::Delete => "delete",
        _ => "change",
    }
}

/// The plan: one line per step, then (with `diffs`) each step's unified diff.
pub(crate) fn plan_text(plan: &TxnPlan, out: &mut String, diffs: bool) {
    plan_text_where(plan, out, diffs, &|_| true);
}

/// The materialised marketplace a step writes into, when it does: its path up to and including `marketplace`.
/// Its files are the embedded plugin, copied, so the text summarises them instead of listing and diffing each.
pub(crate) fn marketplace_of(s: &TxnStep) -> Option<String> {
    let path = s.path.replace('\\', "/");
    ["/marketplace/plugin/", "/marketplace/.claude-plugin/"]
        .iter()
        .find_map(|m| path.find(m).map(|i| path[..i + "/marketplace".len()].to_string()))
}

/// The plan as [`plan_text`] shows it, with the materialised marketplace's steps summarised: one line per action
/// with the file count, and no diffs.
pub(crate) fn plan_text_summarised(plan: &TxnPlan, out: &mut String, diffs: bool) {
    if plan.steps.is_empty() {
        out.push_str("nothing to change\n");
        return;
    }
    let mut summary: Vec<(&'static str, String, usize)> = Vec::new();
    for s in &plan.steps {
        match marketplace_of(s).filter(|_| !is_refused(s)) {
            Some(dir) => match summary.iter_mut().find(|(v, d, _)| *v == verb(s.action) && *d == dir) {
                Some(entry) => entry.2 += 1,
                None => summary.push((verb(s.action), dir, 1)),
            },
            None => step_line(s, out),
        }
    }
    for (v, dir, n) in &summary {
        out.push_str(&format!("  {v:<10} {dir}/ ({n} file(s) of the embedded plugin)\n"));
    }
    if diffs {
        diffs_text(plan, out, &|s| marketplace_of(s).is_none());
    }
}

/// [`plan_text`], diffing only the steps `diff_of` selects (the others are listed only).
pub(crate) fn plan_text_where(plan: &TxnPlan, out: &mut String, diffs: bool, diff_of: &dyn Fn(&TxnStep) -> bool) {
    if plan.steps.is_empty() {
        out.push_str("nothing to change\n");
        return;
    }
    for s in &plan.steps {
        step_line(s, out);
    }
    if diffs {
        diffs_text(plan, out, diff_of);
    }
}

/// One step's line: its action and path.
fn step_line(s: &TxnStep, out: &mut String) {
    if is_refused(s) {
        out.push_str(&format!("  {:<10} {} (left unchanged)\n", "refused", s.path));
    } else {
        out.push_str(&format!("  {:<10} {}\n", verb(s.action), s.path));
    }
}

/// The unified diff of each step `diff_of` selects, then a blank line.
fn diffs_text(plan: &TxnPlan, out: &mut String, diff_of: &dyn Fn(&TxnStep) -> bool) {
    for s in plan.steps.iter().filter(|s| diff_of(s)) {
        out.push('\n');
        out.push_str(&s.diff);
        if !s.diff.ends_with('\n') {
            out.push('\n');
        }
    }
    out.push('\n');
}

/// The closing line of an applied (or not applied) plan.
pub(crate) fn result_text(plan: &TxnPlan, result: Option<&TxnResult>, out: &mut String, apply_hint: &str) {
    match result {
        Some(r) if r.rolled_back => {
            out.push_str(&format!("rolled back transaction {}\n", r.id));
        }
        Some(r) => {
            out.push_str(&format!(
                "applied {} change(s) as transaction {} (undo: caster rollback {})\n",
                r.applied.len(),
                r.id,
                r.id
            ));
        }
        None if plan.steps.iter().all(is_refused) => {}
        None => out.push_str(&format!("nothing written: {apply_hint}\n")),
    }
}

/// `rollback --list`.
pub(crate) fn txn_list_text(list: &[TxnSummary], out: &mut String) {
    if list.is_empty() {
        out.push_str("no journaled transaction\n");
        return;
    }
    for t in list {
        let when = t
            .created
            .map(|c| c.format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_default();
        let state = serde_json::to_value(t.state)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        out.push_str(&format!(
            "{}  {:<9} {:<10} {} path(s)  {}\n",
            t.id, t.label, state, t.paths, when
        ));
    }
}

/// Whether the text should show the diffs: not when quiet.
pub(crate) fn show_diffs(opts: &RenderOpts) -> bool {
    !opts.quiet
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(path: &str, action: TxnAction, diff: &str) -> TxnStep {
        let mut s = TxnStep::default();
        s.path = path.into();
        s.action = action;
        s.diff = diff.into();
        s
    }

    #[test]
    fn adopt_plan_text_summarises_the_marketplace() {
        let mut plan = TxnPlan::default();
        plan.steps = vec![
            step("/u/config.toml", TxnAction::Replace, "--- a\n+++ b\n+[projects.x]\n"),
            step("/m/caster/marketplace/plugin/.mcp.json", TxnAction::Create, "+{}\n"),
            step(
                "/m/caster/marketplace/plugin/skills/a/SKILL.md",
                TxnAction::Create,
                "+a\n",
            ),
            step(
                "C:\\m\\caster\\marketplace\\.claude-plugin\\marketplace.json",
                TxnAction::Create,
                "+{}\n",
            ),
            step("/m/caster/marketplace/plugin/old.md", TxnAction::Delete, "-old\n"),
            step("/p/.claude/settings.json", TxnAction::JsonMerge, "refused: comments\n"),
        ];
        let mut out = String::new();
        plan_text_summarised(&plan, &mut out, true);
        assert!(out.contains("  replace    /u/config.toml\n"), "{out}");
        assert!(
            out.contains("  refused    /p/.claude/settings.json (left unchanged)\n"),
            "{out}"
        );
        assert!(
            out.contains("  create     /m/caster/marketplace/ (2 file(s) of the embedded plugin)\n"),
            "{out}"
        );
        assert!(
            out.contains("  create     C:/m/caster/marketplace/ (1 file(s)"),
            "{out}"
        );
        assert!(out.contains("  delete     /m/caster/marketplace/ (1 file(s)"), "{out}");
        assert!(out.contains("+[projects.x]"), "other steps are diffed");
        assert!(
            !out.contains("+a\n") && !out.contains("-old"),
            "the plugin files are not: {out}"
        );
        assert!(!out.contains("SKILL.md"), "nor listed one by one");
    }
}
