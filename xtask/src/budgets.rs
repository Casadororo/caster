//! `xtask budgets`: the context budgets of the plugin's skills (architecture §10.2) and of the MCP server (§9).
//!
//! | Rule | What it checks |
//! |---|---|
//! | BUD001 | a skill's `description` plus `when_to_use` is 1,000 characters or fewer |
//! | BUD002 | a skill's body is under 300 lines |
//! | BUD003 | a skill's body begins with a short "When not to use" |
//! | BUD004 | the description states its negative triggers ("Not for …") |
//! | BUD005 | the skill listing (every skill the model may invoke) costs 1,500 tokens or fewer |
//! | BUD006 | the MCP tool listing for the default families stays under its budget (1,800 tokens) |
//! | BUD007 | each MCP tool's listing entry, and its representative call, stay within `evals/mcp_budget.toml` |
//!
//! Token counts are estimates: compact bytes divided by 4, rounded up, the unit of `caster_mcp::estimate_tokens`.
//!
//! The MCP part reads `evals/mcp_budget.toml`:
//!
//! ```toml
//! listing_max = 1800            # the whole tools/list of the default families
//! [tool.status]
//! listing = 150                 # this tool's entry in tools/list
//! call = 500                    # the result of one representative call
//! args = { }                    # that call's arguments (absent: no call)
//! ```
//!
//! `[tools.<name>]` is accepted for `[tool.<name>]`. The listing and the calls come from the built `caster`
//! binary (`mcp serve`), run in a throw-away project with a scrubbed environment and a temporary home, so no
//! call reaches a real provider; `--listing <file>` reads a saved `tools/list` result instead and skips calls.

use crate::util::{Finding, fail, read_optional, rel, report, root_or_default};
use anyhow::{Context, Result, bail};
use gray_matter::Matter;
use gray_matter::engine::YAML;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitCode, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

/// The skills dir, relative to the root.
pub const SKILLS_DIR: &str = "plugin/skills";
/// The MCP budget file, relative to the root.
pub const MCP_BUDGET: &str = "evals/mcp_budget.toml";
/// `description` + `when_to_use`, in characters (Claude Code truncates at 1,536).
pub const SKILL_TEXT_MAX: usize = 1000;
/// Body lines.
pub const SKILL_BODY_MAX_LINES: usize = 300;
/// The whole skill listing, in tokens.
pub const SKILL_LISTING_MAX: usize = 1500;
/// The default families' tool listing, in tokens, when the budget file does not say.
pub const MCP_LISTING_MAX: usize = 1800;
/// How long the MCP server may take to answer one request.
const MCP_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Default, clap::Args)]
pub struct BudgetsArgs {
    /// The `caster` binary for the MCP part; defaults to the one in this workspace's target dir.
    #[arg(long, value_name = "FILE")]
    pub caster: Option<PathBuf>,
    /// A saved `tools/list` result to measure instead of running the binary (no representative calls).
    #[arg(long, value_name = "FILE")]
    pub listing: Option<PathBuf>,
    /// Check the skills only.
    #[arg(long)]
    pub skills_only: bool,
    /// The repository root; defaults to this workspace.
    #[arg(long, value_name = "DIR")]
    pub root: Option<PathBuf>,
}

/// Token estimate of a text: bytes divided by 4, rounded up.
pub fn tokens(text: &str) -> usize {
    text.len().div_ceil(4)
}

/// Token estimate of a JSON value's compact serialisation.
pub fn json_tokens(v: &Value) -> usize {
    tokens(&serde_json::to_string(v).unwrap_or_default())
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct SkillFront {
    name: String,
    description: String,
    when_to_use: String,
    #[serde(rename = "disable-model-invocation")]
    disable_model_invocation: bool,
}

/// One skill as the budgets see it.
#[derive(Debug, Clone)]
pub struct Skill {
    pub path: String,
    pub name: String,
    /// `description` and `when_to_use`, joined by a space.
    pub text: String,
    pub body: String,
    pub model_invoked: bool,
}

/// Reads every `plugin/skills/<name>/SKILL.md`, sorted by name.
pub fn read_skills(root: &Path) -> Result<Vec<Skill>> {
    let dir = root.join(SKILLS_DIR);
    let mut out = Vec::new();
    if !dir.is_dir() {
        return Ok(out);
    }
    let mut entries: Vec<PathBuf> = std::fs::read_dir(&dir)
        .with_context(|| format!("cannot list {}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path().join("SKILL.md")))
        .filter(|p| p.is_file())
        .collect();
    entries.sort();
    let matter = Matter::<YAML>::new();
    for path in entries {
        let text = std::fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
        let text = text.replace("\r\n", "\n");
        let parsed = matter
            .parse::<SkillFront>(&text)
            .map_err(|e| anyhow::anyhow!("{}: bad frontmatter: {e}", path.display()))?;
        let front = parsed.data.unwrap_or_default();
        let dir_name = path
            .parent()
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let joined = [front.description.trim(), front.when_to_use.trim()]
            .iter()
            .filter(|s| !s.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(" ");
        out.push(Skill {
            path: rel(root, &path),
            name: if front.name.is_empty() { dir_name } else { front.name },
            text: joined,
            body: parsed.content,
            model_invoked: !front.disable_model_invocation,
        });
    }
    Ok(out)
}

/// The line a skill contributes to the listing the model sees.
fn listing_line(s: &Skill) -> String {
    format!("- caster:{}: {}\n", s.name, s.text)
}

/// BUD001 to BUD005.
pub fn skill_findings(skills: &[Skill]) -> (Vec<Finding>, usize) {
    let mut f = Vec::new();
    for s in skills {
        let chars = s.text.chars().count();
        if chars > SKILL_TEXT_MAX {
            f.push(Finding::file(
                &s.path,
                "BUD001",
                format!("description + when_to_use is {chars} characters; the budget is {SKILL_TEXT_MAX}"),
            ));
        }
        let lines = s.body.lines().count();
        if lines >= SKILL_BODY_MAX_LINES {
            f.push(Finding::file(
                &s.path,
                "BUD002",
                format!("the body is {lines} lines; it must stay under {SKILL_BODY_MAX_LINES}"),
            ));
        }
        let opening: Vec<&str> = s.body.lines().filter(|l| !l.trim().is_empty()).take(3).collect();
        if !opening.iter().any(|l| l.to_lowercase().contains("when not to use")) {
            f.push(Finding::file(
                &s.path,
                "BUD003",
                "the body must begin with a short \"When not to use\"",
            ));
        }
        if !s.text.to_lowercase().contains("not for") {
            f.push(Finding::file(
                &s.path,
                "BUD004",
                "the description must state its negative triggers (\"Not for …\")",
            ));
        }
    }
    let listing: usize = skills
        .iter()
        .filter(|s| s.model_invoked)
        .map(|s| tokens(&listing_line(s)))
        .sum();
    if listing > SKILL_LISTING_MAX {
        f.push(Finding::file(
            SKILLS_DIR,
            "BUD005",
            format!("the skill listing is about {listing} tokens; the budget is {SKILL_LISTING_MAX}"),
        ));
    }
    (f, listing)
}

/// One tool's budget.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ToolBudget {
    pub listing: Option<usize>,
    pub call: Option<usize>,
    pub args: Option<toml::Table>,
}

/// `evals/mcp_budget.toml`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct McpBudget {
    pub listing_max: Option<usize>,
    pub tool: BTreeMap<String, ToolBudget>,
    pub tools: BTreeMap<String, ToolBudget>,
}

impl McpBudget {
    pub fn parse(text: &str) -> Result<Self> {
        let mut b: McpBudget = toml::from_str(text).context("cannot parse the MCP budget file")?;
        let extra = std::mem::take(&mut b.tools);
        b.tool.extend(extra);
        Ok(b)
    }
}

/// BUD006 and BUD007 on a listing (`{"tools": [...]}`) and the representative call results by tool.
pub fn mcp_findings(budget: &McpBudget, listing: &Value, calls: &BTreeMap<String, Value>) -> (Vec<Finding>, usize) {
    let mut f = Vec::new();
    let total = json_tokens(listing);
    let max = budget.listing_max.unwrap_or(MCP_LISTING_MAX);
    if total > max {
        f.push(Finding::file(
            MCP_BUDGET,
            "BUD006",
            format!("the tool listing is about {total} tokens; the budget is {max}"),
        ));
    }
    let tools: Vec<&Value> = listing
        .get("tools")
        .and_then(Value::as_array)
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    for t in &tools {
        let name = t.get("name").and_then(Value::as_str).unwrap_or_default();
        let Some(b) = budget.tool.get(name) else {
            f.push(Finding::file(
                MCP_BUDGET,
                "BUD007",
                format!("tool {name} has no budget"),
            ));
            continue;
        };
        if let Some(max) = b.listing {
            let n = json_tokens(t);
            if n > max {
                f.push(Finding::file(
                    MCP_BUDGET,
                    "BUD007",
                    format!("tool {name}: the listing entry is about {n} tokens; the budget is {max}"),
                ));
            }
        }
        if let (Some(max), Some(result)) = (b.call, calls.get(name)) {
            let n = json_tokens(result);
            if n > max {
                f.push(Finding::file(
                    MCP_BUDGET,
                    "BUD007",
                    format!("tool {name}: the representative call returns about {n} tokens; the budget is {max}"),
                ));
            }
        }
    }
    for name in budget.tool.keys() {
        if !tools
            .iter()
            .any(|t| t.get("name").and_then(Value::as_str) == Some(name))
        {
            f.push(Finding::file(
                MCP_BUDGET,
                "BUD007",
                format!("{name} has a budget but is not served"),
            ));
        }
    }
    (f, total)
}

/// A minimal MCP client over a spawned `caster mcp serve`.
struct McpClient {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    next_id: u64,
}

impl McpClient {
    fn spawn(mut cmd: Command) -> Result<Self> {
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = cmd.spawn().context("cannot start `caster mcp serve`")?;
        let stdin = child.stdin.take().context("no stdin")?;
        let stdout = child.stdout.take().context("no stdout")?;
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            stdin,
            lines: rx,
            next_id: 1,
        })
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id += 1;
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        writeln!(self.stdin, "{msg}").context("cannot write to the MCP server")?;
        self.stdin.flush()?;
        loop {
            let line = self
                .lines
                .recv_timeout(MCP_TIMEOUT)
                .with_context(|| format!("no answer to {method} within {}s", MCP_TIMEOUT.as_secs()))?;
            let v: Value = serde_json::from_str(&line).with_context(|| format!("not JSON-RPC: {line}"))?;
            if v.get("id") != Some(&json!(id)) {
                continue;
            }
            if let Some(e) = v.get("error") {
                bail!("{method} failed: {e}");
            }
            return Ok(v.get("result").cloned().unwrap_or(Value::Null));
        }
    }

    fn notify(&mut self, method: &str) -> Result<()> {
        writeln!(self.stdin, "{}", json!({"jsonrpc": "2.0", "method": method}))?;
        self.stdin.flush()?;
        Ok(())
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The variables the scrubbed MCP server keeps from xtask's environment: what a process needs to start.
const KEPT_VARS: &[&str] = &[
    "PATH",
    "SYSTEMROOT",
    "SystemRoot",
    "WINDIR",
    "TEMP",
    "TMP",
    "TMPDIR",
    "COMSPEC",
    "PATHEXT",
];

/// Runs `caster mcp serve` in a throw-away project and returns its listing and the representative calls.
pub fn measure(caster: &Path, budget: &McpBudget) -> Result<(Value, BTreeMap<String, Value>)> {
    measure_with(caster, budget, &[])
}

/// [`measure`] with extra `mcp serve` arguments (`--families admin`).
pub fn measure_with(
    caster: &Path,
    budget: &McpBudget,
    serve_args: &[&str],
) -> Result<(Value, BTreeMap<String, Value>)> {
    let scratch = crate::util::ScratchDir::new("xtask-budgets")?;
    let home = scratch.path().join("home");
    let project = scratch.path().join("project");
    std::fs::create_dir_all(&home)?;
    std::fs::create_dir_all(&project)?;
    std::fs::write(project.join("caster.toml"), "[project]\nname = \"budgets\"\n")?;
    let mut git = Command::new("git");
    git.current_dir(&project)
        .args(["-c", "init.defaultBranch=main", "init", "-q"])
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", if cfg!(windows) { "NUL" } else { "/dev/null" })
        .env("GIT_TEMPLATE_DIR", "");
    crate::util::output(&mut git, "git init")?;

    let mut cmd = Command::new(caster);
    cmd.current_dir(&project)
        .args(["mcp", "serve"])
        .args(serve_args)
        .env_clear();
    for k in KEPT_VARS {
        if let Some(v) = std::env::var_os(k) {
            cmd.env(k, v);
        }
    }
    for k in ["HOME", "USERPROFILE"] {
        cmd.env(k, &home);
    }
    for (k, sub) in [
        ("APPDATA", "AppData/Roaming"),
        ("LOCALAPPDATA", "AppData/Local"),
        ("XDG_CONFIG_HOME", ".config"),
        ("XDG_DATA_HOME", ".local/share"),
        ("XDG_CACHE_HOME", ".cache"),
    ] {
        cmd.env(k, home.join(sub));
    }
    cmd.env("GIT_CONFIG_NOSYSTEM", "1");
    let mut client = McpClient::spawn(cmd)?;
    client.request(
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "xtask-budgets", "version": "0"}}),
    )?;
    client.notify("notifications/initialized")?;
    let mut tools: Vec<Value> = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let params = cursor.as_ref().map_or_else(|| json!({}), |c| json!({"cursor": c}));
        let page = client.request("tools/list", params)?;
        tools.extend(page.get("tools").and_then(Value::as_array).cloned().unwrap_or_default());
        cursor = page.get("nextCursor").and_then(Value::as_str).map(str::to_string);
        if cursor.is_none() {
            break;
        }
    }
    let mut calls = BTreeMap::new();
    for (name, b) in &budget.tool {
        let (Some(args), Some(_)) = (&b.args, b.call) else {
            continue;
        };
        let args = serde_json::to_value(args)?;
        let result = client.request("tools/call", json!({"name": name, "arguments": args}))?;
        calls.insert(name.clone(), result);
    }
    Ok((json!({ "tools": tools }), calls))
}

pub fn run(args: &BudgetsArgs) -> ExitCode {
    let root = root_or_default(args.root.as_deref());
    match run_at(&root, args) {
        Ok((f, summary)) => report("budgets", f, &summary),
        Err(e) => fail("budgets", &e),
    }
}

fn run_at(root: &Path, args: &BudgetsArgs) -> Result<(Vec<Finding>, String)> {
    let skills = read_skills(root)?;
    let (mut f, listing) = skill_findings(&skills);
    let mut summary = format!("{} skills, listing ~{listing} tokens", skills.len());
    if args.skills_only {
        return Ok((f, summary));
    }
    let Some(text) = read_optional(&root.join(MCP_BUDGET))? else {
        println!("budgets: {MCP_BUDGET} is not present; MCP budgets skipped");
        return Ok((f, summary));
    };
    let budget = McpBudget::parse(&text)?;
    let (listing, calls) = match &args.listing {
        Some(file) => {
            let text = std::fs::read_to_string(file).with_context(|| format!("cannot read {}", file.display()))?;
            (
                serde_json::from_str(&text).context("the saved listing is not JSON")?,
                BTreeMap::new(),
            )
        }
        None => {
            let caster = match &args.caster {
                Some(p) => p.clone(),
                None => crate::util::workspace_bin(root, "caster")
                    .context("the caster binary is not built: run `cargo build -p caster --bins` first")?,
            };
            measure(&caster, &budget)?
        }
    };
    let (mf, total) = mcp_findings(&budget, &listing, &calls);
    f.extend(mf);
    summary.push_str(&format!(", MCP listing ~{total} tokens, {} call(s)", calls.len()));
    Ok((f, summary))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(dir: &Path, name: &str, front: &str, body: &str) {
        let d = dir.join(SKILLS_DIR).join(name);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("SKILL.md"), format!("---\n{front}\n---\n{body}")).unwrap();
    }

    #[test]
    fn budgets_skills_pass_and_fail_by_rule() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        skill(
            root,
            "good",
            "name: good\ndescription: Route the work. Not for reviews.\nwhen_to_use: In a caster repo.",
            "When not to use: outside a caster repo.\n\n# Good\n",
        );
        skill(
            root,
            "long",
            &format!("name: long\ndescription: \"{}\"", "x".repeat(1001)),
            &format!("# Long\n{}", "line\n".repeat(300)),
        );
        skill(
            root,
            "hidden",
            "name: hidden\ndescription: Owner only. Not for agents.\ndisable-model-invocation: true",
            "## When not to use\nAlways.\n",
        );
        let skills = read_skills(root).unwrap();
        assert_eq!(
            skills.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["good", "hidden", "long"]
        );
        assert_eq!(skills[0].text, "Route the work. Not for reviews. In a caster repo.");
        assert!(!skills[1].model_invoked);
        let (f, listing) = skill_findings(&skills);
        let rules: Vec<(&str, &str)> = f.iter().map(|x| (x.path.as_str(), x.rule.as_str())).collect();
        let long = "plugin/skills/long/SKILL.md";
        assert_eq!(
            rules,
            vec![(long, "BUD001"), (long, "BUD002"), (long, "BUD003"), (long, "BUD004")],
            "{f:#?}"
        );
        // The hidden skill is not in the listing.
        let expected = tokens(&listing_line(&skills[0])) + tokens(&listing_line(&skills[2]));
        assert_eq!(listing, expected);
    }

    #[test]
    fn budgets_skill_listing_total_is_capped() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..8 {
            skill(
                dir.path(),
                &format!("s{i}"),
                &format!("name: s{i}\ndescription: \"{} Not for x.\"", "word ".repeat(180)),
                "When not to use: never.\n",
            );
        }
        let (f, listing) = skill_findings(&read_skills(dir.path()).unwrap());
        assert!(listing > SKILL_LISTING_MAX);
        assert_eq!(f.iter().map(|x| x.rule.as_str()).collect::<Vec<_>>(), ["BUD005"]);
    }

    #[test]
    fn budgets_mcp_listing_and_calls() {
        let budget = McpBudget::parse(
            "listing_max = 30\n[tool.status]\nlisting = 40\ncall = 10\nargs = {}\n[tools.next]\nlisting = 5\n\
             [tool.gone]\nlisting = 5\n",
        )
        .unwrap();
        let listing = json!({"tools": [
            {"name": "status", "description": "The status card."},
            {"name": "next", "description": "The next actions, ranked."},
            {"name": "extra", "description": "x"},
        ]});
        let mut calls = BTreeMap::new();
        calls.insert(
            "status".to_string(),
            json!({"content": [{"type": "text", "text": "a long enough result"}]}),
        );
        let (f, total) = mcp_findings(&budget, &listing, &calls);
        assert_eq!(total, json_tokens(&listing));
        let shown: Vec<String> = f.iter().map(|x| x.message.clone()).collect();
        assert!(
            shown.iter().any(|m| m.starts_with("the tool listing is about")),
            "{shown:?}"
        );
        assert!(
            shown.iter().any(|m| m.starts_with("tool next: the listing entry")),
            "{shown:?}"
        );
        assert!(
            shown
                .iter()
                .any(|m| m.starts_with("tool status: the representative call")),
            "{shown:?}"
        );
        assert!(shown.contains(&"tool extra has no budget".to_string()));
        assert!(shown.contains(&"gone has a budget but is not served".to_string()));
        assert_eq!(f.len(), 5, "{shown:?}");
    }
}
