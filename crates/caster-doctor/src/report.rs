//! `caster report`: a redacted support bundle (architecture §8.3).
//!
//! Included: the versions, the effective config, the doctor report, the last 50 ledger lines with their free-text
//! fields omitted, and the tail of `hooks.log`. Never included: credentials, transcripts, the environment, or
//! anything under the Claude home, none of which this code reads. The whole bundle then passes two redactions:
//! home paths become `~`, and every secret pattern of `caster_formats::secrets` becomes `[redacted: <class>]`.

use crate::ops::{doctor_text, run_checks};
use crate::site;
use caster_contracts::meta::ReportOutput;
use caster_contracts::{CasterError, ErrorCode};
use caster_op::{Ctx, RenderOpts};
use regex::Regex;
use serde_json::Value;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// The ledger lines included, newest last.
pub(crate) const LEDGER_LINES: usize = 50;

/// The `hooks.log` lines included, newest last.
pub(crate) const HOOKS_LOG_LINES: usize = 200;

/// Ledger fields that carry free text (prompt text, answers, reasons, titles, the owner's login): their string
/// values are omitted.
const TEXT_KEYS: &[&str] = &[
    "prompt",
    "answer",
    "reason",
    "title",
    "question",
    "context",
    "text",
    "summary",
    "message",
    "body",
    "options",
    "user",
    "numbers",
    "deviations",
    "open",
];

const OMITTED: &str = "[omitted]";

/// A JSON value with the string values of [`TEXT_KEYS`] omitted, recursively.
fn scrub(v: &mut Value) {
    match v {
        Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                if TEXT_KEYS.contains(&k.as_str()) {
                    match x {
                        Value::String(s) => *s = OMITTED.to_string(),
                        Value::Array(items) => {
                            for item in items.iter_mut() {
                                if item.is_string() {
                                    *item = Value::String(OMITTED.to_string());
                                } else {
                                    scrub(item);
                                }
                            }
                        }
                        other => scrub(other),
                    }
                } else {
                    scrub(x);
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(scrub),
        _ => {}
    }
}

/// The last `n` non-blank lines of a file, if it exists. Reads at most the last 1 MiB.
fn last_lines(p: &Path, n: usize) -> Option<Vec<String>> {
    let text = caster_io::fsx::tail(p, 1024 * 1024).ok()?;
    let lines: Vec<String> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect();
    let skip = lines.len().saturating_sub(n);
    Some(lines.into_iter().skip(skip).collect())
}

/// The last `n` ledger lines across the rotated files and the live one, oldest first; `None` when the project has
/// no ledger yet.
fn last_ledger_lines(ops_dir: &Path, n: usize) -> Option<Vec<String>> {
    let files = caster_io::ledger::Ledger::open(ops_dir).ok()?.files();
    if files.is_empty() {
        return None;
    }
    let mut out: Vec<String> = Vec::new();
    for f in files.iter().rev() {
        let want = n - out.len();
        let mut lines = last_lines(f, want).unwrap_or_default();
        lines.append(&mut out);
        out = lines;
        if out.len() >= n {
            break;
        }
    }
    Some(out)
}

/// The spellings of a home directory a bundle may hold: as given, with `/`, JSON-escaped, and Git Bash's
/// `/c/...` form.
fn home_variants(home: &Path) -> Vec<String> {
    let h = home.display().to_string();
    let h = h.trim_end_matches(['/', '\\']).to_string();
    if h.len() < 2 {
        return Vec::new();
    }
    let mut out = vec![h.clone(), h.replace('\\', "/"), h.replace('\\', "\\\\")];
    let fwd = h.replace('\\', "/");
    let b = fwd.as_bytes();
    if b.len() > 2 && b[1] == b':' && b[0].is_ascii_alphabetic() {
        out.push(format!("/{}{}", (b[0] as char).to_ascii_lowercase(), &fwd[2..]));
    }
    out.sort_by_key(|s| std::cmp::Reverse(s.len()));
    out.dedup();
    out
}

/// A bundle with home paths replaced by `~` and every secret value replaced by `[redacted: <class>]`, and the
/// number of replacements. `homes` are every home directory the bundle may name (`HOME` and `USERPROFILE` differ
/// under Git Bash or with a redirected `HOME`).
pub fn redact_bundle(text: &str, homes: &[PathBuf]) -> (String, u32) {
    let mut count = 0u32;
    let mut out = text.to_string();
    // Longest first, so a home inside another home's path is not matched first.
    let mut variants: Vec<String> = homes.iter().flat_map(|h| home_variants(h)).collect();
    variants.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    variants.dedup();
    if !variants.is_empty() {
        let alts: Vec<String> = variants.iter().map(|v| regex::escape(v)).collect();
        let flags = if cfg!(windows) { "(?i)" } else { "" };
        if let Ok(re) = Regex::new(&format!(r"{flags}({})([^A-Za-z0-9_.\-]|$)", alts.join("|"))) {
            count += u32::try_from(re.find_iter(&out).count()).unwrap_or(u32::MAX);
            out = re.replace_all(&out, "~$2").into_owned();
        }
    }
    let before = out.matches("[redacted: ").count();
    out = caster_formats::secrets::redact(&out);
    let after = out.matches("[redacted: ").count();
    count = count.saturating_add(u32::try_from(after.saturating_sub(before)).unwrap_or(u32::MAX));
    (out, count)
}

/// The home directories of a context: `HOME` and `USERPROFILE`, each once.
fn homes(ctx: &Ctx) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for k in ["HOME", "USERPROFILE"] {
        if let Some(v) = ctx.env.get(k).map(str::trim).filter(|v| !v.is_empty()) {
            let p = PathBuf::from(v);
            if !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

/// The default bundle path: `<ops>/reports/report-<time>.md` (the project's ops dir, else the ops root), so a
/// bundle never lands in the repository unasked.
fn default_path(ctx: &Ctx) -> PathBuf {
    let base = match &ctx.project {
        Some(p) => p.ops_dir.clone(),
        None => caster_core::config::ops_root(&ctx.user),
    };
    base.join("reports")
        .join(format!("report-{}.md", ctx.now().format("%Y%m%d-%H%M%S")))
}

/// Writes the bundle and says what it holds.
pub(crate) fn report(ctx: &Ctx, out: Option<&Path>) -> Result<ReportOutput, CasterError> {
    let mut included = Vec::new();
    let mut doc = String::new();
    let _ = writeln!(
        doc,
        "# caster report\n\nGenerated {} UTC.\n",
        ctx.now().format("%Y-%m-%d %H:%M:%S")
    );

    // Versions.
    let v = crate::ops::version_output(ctx);
    let _ = writeln!(
        doc,
        "## Versions\n\ncaster {} (contract {}, target {}{}), {} {}\n",
        v.version,
        v.contract,
        v.target,
        v.commit.as_deref().map(|c| format!(", commit {c}")).unwrap_or_default(),
        std::env::consts::OS,
        std::env::consts::ARCH,
    );
    included.push("versions".to_string());

    // The effective config.
    doc.push_str("## Effective config\n\n");
    match (&ctx.project, &ctx.project_error) {
        (Some(p), _) => {
            let _ = writeln!(
                doc,
                "caster.toml ({}, {:?}):\n\n```json\n{}\n```\n",
                site::shown(&p.root.join("caster.toml")),
                p.config_source,
                serde_json::to_string_pretty(&p.config).unwrap_or_default()
            );
        }
        (None, Some(e)) => {
            let _ = writeln!(doc, "caster.toml does not load: {:?}: {}\n", e.code, e.message);
        }
        (None, None) => doc.push_str("No caster.toml here.\n\n"),
    }
    let _ = writeln!(
        doc,
        "User config ({}):\n\n```json\n{}\n```\n",
        ctx.user_file
            .as_deref()
            .map(site::shown)
            .unwrap_or_else(|| "defaults".into()),
        serde_json::to_string_pretty(&ctx.user).unwrap_or_default()
    );
    included.push("config".to_string());

    // The doctor report.
    let report = run_checks(ctx, &[])?;
    doc.push_str("## Doctor\n\n```\n");
    doctor_text(&report, &mut doc, &RenderOpts::default());
    doc.push_str("```\n\n");
    included.push("doctor".to_string());

    // The ledger and hooks.log of the project's ops dir.
    if let Some(p) = &ctx.project {
        if let Some(lines) = last_ledger_lines(&p.ops_dir, LEDGER_LINES) {
            let _ = writeln!(doc, "## Ledger (last {} lines, free text omitted)\n\n```", lines.len());
            for l in lines {
                match serde_json::from_str::<Value>(&l) {
                    Ok(mut v) => {
                        scrub(&mut v);
                        doc.push_str(&serde_json::to_string(&v).unwrap_or_default());
                    }
                    Err(_) => doc.push_str("[a line that does not parse, omitted]"),
                }
                doc.push('\n');
            }
            doc.push_str("```\n\n");
            included.push("ledger".to_string());
        }
        if let Some(lines) = last_lines(&p.ops_dir.join("hooks.log"), HOOKS_LOG_LINES) {
            let _ = writeln!(doc, "## hooks.log (last {} lines)\n\n```", lines.len());
            for l in lines {
                doc.push_str(&caster_io::text::one_line(&l, 400));
                doc.push('\n');
            }
            doc.push_str("```\n\n");
            included.push("hooks.log".to_string());
        }
    }

    let (text, redactions) = redact_bundle(&doc, &homes(ctx));
    let path = match out {
        Some(p) if p.is_absolute() => p.to_path_buf(),
        Some(p) => ctx.cwd.join(p),
        None => default_path(ctx),
    };
    if path.is_dir() {
        return Err(CasterError::new(
            ErrorCode::Usage,
            format!("--out {} is a directory; name a file", path.display()),
        ));
    }
    caster_io::fsx::atomic_write(&path, text.as_bytes())?;
    let mut o = ReportOutput::default();
    o.path = site::shown(&path);
    o.included = included;
    o.redactions = redactions;
    Ok(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doctor_report_scrub_omits_free_text_only() {
        let mut v: Value = serde_json::json!({"kind": "owner.act", "act": "answer", "answer": "secret plan",
            "question": 3, "provenance": {"tty": {"user": "someone"}}, "id": "G1-S2",
            "report": {"numbers": ["p95 41 ms"], "sha": "9c1e2d4"}});
        scrub(&mut v);
        assert_eq!(v["answer"], "[omitted]");
        assert_eq!(v["question"], 3);
        assert_eq!(v["provenance"]["tty"]["user"], "[omitted]");
        assert_eq!(v["id"], "G1-S2");
        assert_eq!(v["report"]["numbers"][0], "[omitted]");
        assert_eq!(v["report"]["sha"], "9c1e2d4");
    }

    #[test]
    fn doctor_report_home_paths_become_tilde() {
        let home = if cfg!(windows) {
            Path::new(r"C:\Users\someone")
        } else {
            Path::new("/home/someone")
        };
        let text = if cfg!(windows) {
            "a C:\\Users\\someone\\x b c:/users/someone/y c \"C:\\\\Users\\\\someone\\\\z\" d /c/Users/someone/w e C:\\Users\\someone2"
        } else {
            "a /home/someone/x b /home/someone c /home/someone2"
        };
        let (out, n) = redact_bundle(text, &[home.to_path_buf()]);
        assert!(!out.contains("someone/") && !out.contains("someone\\"), "{out}");
        assert!(out.contains("someone2"), "a longer name is another home: {out}");
        assert!(n >= 2, "{n}");
    }

    #[test]
    fn doctor_report_secrets_are_redacted_and_counted() {
        // Built at run time so the repository never holds a token-shaped literal (AGENTS.md).
        let token = format!("{}_{}", "ghp", "abcdefghijklmnopqrstuvwxyz0123456789AB");
        let (out, n) = redact_bundle(&format!("token: {token}\n"), &[]);
        assert!(!out.contains("abcdefghijklmnop"), "{out}");
        assert_eq!(n, 1);
    }

    #[test]
    fn doctor_report_ledger_tail_spans_rotated_files() {
        let dir = tempfile::tempdir().unwrap();
        let lines = |from: usize, to: usize| -> String { (from..to).map(|i| format!("{{\"n\":{i}}}\n")).collect() };
        std::fs::write(dir.path().join("ledger.2026-01.jsonl"), lines(0, 40)).unwrap();
        std::fs::write(dir.path().join("ledger.jsonl"), format!("{}\n", lines(40, 60))).unwrap();
        let got = last_ledger_lines(dir.path(), LEDGER_LINES).unwrap();
        let want: Vec<String> = (10..60).map(|i| format!("{{\"n\":{i}}}")).collect();
        assert_eq!(got, want);
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(last_ledger_lines(empty.path(), LEDGER_LINES), None);
    }

    #[test]
    fn doctor_report_redacts_every_home() {
        let (a, b) = if cfg!(windows) {
            (PathBuf::from(r"C:\Users\someone"), PathBuf::from(r"D:\homes\someone"))
        } else {
            (PathBuf::from("/home/someone"), PathBuf::from("/srv/homes/someone"))
        };
        let text = format!("x {} y {} z\n", a.join("p").display(), b.join("q").display());
        let (out, n) = redact_bundle(&text, &[a, b]);
        assert!(!out.contains("someone"), "{out}");
        assert_eq!(n, 2, "{out}");
    }
}
