//! caster-templates: the embedded `templates/` directory and its rendering with minijinja, strict undefined
//! (architecture §7.15, §16).
//!
//! A template's name is its path under `templates/`, with `/` separators (`hooks/pre-commit.sh.j2`). Every file
//! renders through minijinja, so a fragment without template syntax renders verbatim. Rendering is strict: a
//! variable the context lacks is an error, never an empty string. Output always has LF line endings, except
//! Windows batch files (`*.cmd`), which get CRLF. Auto-escaping follows the output's extension: `*.html` is
//! HTML-escaped, and `*.json` and `*.js` print values as JSON.
//!
//! Partials (`*.part.j2`) are included by other templates; [`list`] leaves them out. Templates under `plugin/`
//! generate committed files of the Claude Code plugin ([`plugin_files`]).
//!
//! # Variables
//!
//! [`init_ctx`] builds every variable the `init` templates need: the sections of `ProjectConfig::default()`
//! (architecture §4.1) with the preset's `gate`, `lane` and `merge` values laid over them; callers override what
//! they detect. A section variable holds every key of its config section, so a template may use any of them.
//!
//! | Variable | Used by | Contents |
//! |---|---|---|
//! | `version` | generated file headers | the caster version |
//! | `preset` | `caster.toml.j2` | the preset name |
//! | `project` | `caster.toml.j2`, `AGENTS.md.j2`, `CLAUDE.md.j2`, `process/*` | `id`, `name`, `owner_language`, `milestone` |
//! | `git` | `caster.toml.j2`, `hooks/*`, `gitattributes.fragment` | `remote`, `integration_branch`, `require_private`, `protected`, `push_refs`, `hooks_path`, `hooks_chain` |
//! | `gate` | `caster.toml.j2`, `hooks/*`, `AGENTS.md.j2` | `verify` (a command or a list of steps), `fast`, `fast_paths`, `timeout_min`, `detach_after_min`; the hooks also need `verify_sha8`, the 8-hex digest of the verify command (`caster_io::gatelog::verify_digest`) |
//! | `lane`, `merge` | `caster.toml.j2` | `setup`, `link_dirs`, `copy_dirs`; `regen` |
//! | `brief` | `caster.toml.j2`, `process/briefs/_TEMPLATE.md.j2` | `max_words` |
//! | `paths` | `AGENTS.md.j2`, `CLAUDE.md.j2`, `process/*`, `gitattributes.fragment` | the `[paths]` section |
//! | `rules` | `AGENTS.md.j2` (audience `all`), `CLAUDE.md.j2` (audience `claude`) | the `[[rule]]` rows of `rules.toml` ([`TemplateCtx::with_rules`]) |
//! | `lfs` | `hooks/*` | whether the repository uses Git LFS |
//! | `own_eol` | `gitattributes.fragment`, `claude.gitattributes.fragment` | the files of the fragment's directory that keep their own line endings (no `eol=lf` rule): names such as `AGENTS.md`, empty by default |
//! | `locale` | `owner/*` | the question markers (`caster_contracts::locale::Locale`) |
//! | `auto_compact_window` | `settings.fragment.json` | the economy profile's window in tokens, or `null` |
//!
//! Templates rendered for one command take their own variables, listed at the top of each file: the brief
//! template (`id`, `title`, `mode`, `executor`, `effort`), the LFS delegate (`hook`), the lane contract
//! (`mode`, and `id`, `brief_path`, `brief_sha`, `base`, `picks` when it names a slice), the owner files
//! (`owner/*`) and the workflow scripts (`workflows/*`).
//!
//! # Filters
//!
//! Besides minijinja's built-ins: `sh_quote` ([`sh_quote`]), `shell_word` ([`shell_word`], an error for a value
//! that cannot be one word), `case_pattern` ([`case_pattern`]), `attr_pattern` ([`attr_pattern`], with an
//! optional suffix argument) and `toml` (a value as an inline TOML value).

use caster_contracts::config::ProjectConfig;
use caster_contracts::locale::Locale;
use caster_contracts::rules::RulesFile;
use caster_contracts::{CasterError, ErrorCode};
use include_dir::{Dir, File, include_dir};
use minijinja::syntax::SyntaxConfig;
use minijinja::value::Serde;
use minijinja::{Environment, ErrorKind, UndefinedBehavior};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::sync::OnceLock;

static TEMPLATES: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/../../templates");

/// The caster version the templates are embedded in.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The presets of `caster init --preset`, each a `presets/<name>.toml`.
pub const PRESETS: &[&str] = &["rust", "node", "python", "go", "dotnet", "generic"];

/// The prefix of the templates that generate the plugin's committed files.
pub const PLUGIN_PREFIX: &str = "plugin/";

/// The suffix of partials: included by other templates, never rendered on their own.
pub const PARTIAL_SUFFIX: &str = ".part.j2";

/// The variables a template renders with.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(transparent)]
pub struct TemplateCtx(pub Map<String, Value>);

impl TemplateCtx {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets a variable, builder style.
    pub fn with(mut self, key: &str, value: Value) -> Self {
        self.0.insert(key.to_string(), value);
        self
    }

    pub fn insert(&mut self, key: &str, value: Value) {
        self.0.insert(key.to_string(), value);
    }

    /// Sets `rules` to every row of a `rules.toml`; the AGENTS.md and CLAUDE.md templates each pick the rows of
    /// their audience.
    pub fn with_rules(self, rules: &RulesFile) -> Self {
        let rows = serde_json::to_value(&rules.rule).unwrap_or_else(|_| Value::Array(Vec::new()));
        self.with("rules", rows)
    }

    /// The value at a dotted path (`gate.verify`), if set.
    pub fn get(&self, path: &str) -> Option<&Value> {
        let mut parts = path.split('.');
        let mut v = self.0.get(parts.next()?)?;
        for p in parts {
            v = v.get(p)?;
        }
        Some(v)
    }

    /// Sets the value at a dotted path, creating objects on the way (`gate.verify_sha8`).
    pub fn set(&mut self, path: &str, value: Value) {
        let mut parts: Vec<&str> = path.split('.').collect();
        let Some(last) = parts.pop() else {
            return;
        };
        let mut map = &mut self.0;
        for p in parts {
            let slot = map.entry(p.to_string()).or_insert_with(|| Value::Object(Map::new()));
            if !slot.is_object() {
                *slot = Value::Object(Map::new());
            }
            let Value::Object(next) = slot else {
                return;
            };
            map = next;
        }
        map.insert(last.to_string(), value);
    }
}

/// Renders the template at `name` (a path under `templates/`).
pub fn render(name: &str, ctx: &TemplateCtx) -> Result<String, CasterError> {
    let name = normalize(name);
    let tmpl = environment().get_template(&name).map_err(|e| match e.kind() {
        ErrorKind::TemplateNotFound => CasterError::new(ErrorCode::NotFound, format!("no template named {name}")),
        _ => CasterError::new(ErrorCode::Internal, format!("template {name} does not parse: {e}")),
    })?;
    let out = tmpl
        .render(Serde(&ctx.0))
        .map_err(|e| CasterError::new(ErrorCode::Internal, format!("template {name} does not render: {e}")))?;
    Ok(finish(&name, out))
}

/// The template names under a prefix, sorted. Partials are left out.
pub fn list(prefix: &str) -> Vec<&'static str> {
    let prefix = normalize(prefix);
    catalog()
        .keys()
        .map(String::as_str)
        .filter(|n| n.starts_with(prefix.as_str()) && !is_partial(n))
        .collect()
}

/// The raw text of a template, partials included.
pub fn source(name: &str) -> Option<&'static str> {
    catalog().get(normalize(name).as_str()).copied()
}

/// Whether a template is a partial (`*.part.j2`).
pub fn is_partial(name: &str) -> bool {
    name.ends_with(PARTIAL_SUFFIX)
}

/// The file a template renders to, relative to its destination: the name without a trailing `.j2`
/// (`hooks/pre-commit.sh.j2` gives `hooks/pre-commit.sh`).
pub fn output_name(name: &str) -> &str {
    name.strip_suffix(".j2").unwrap_or(name)
}

/// A preset's values (`presets/<name>.toml`) as JSON: `gate`, `lane` and `merge`.
pub fn preset(name: &str) -> Result<Value, CasterError> {
    let file = format!("presets/{name}.toml");
    let text = source(&file).ok_or_else(|| {
        CasterError::new(
            ErrorCode::NotFound,
            format!("no preset named {name}; the presets are {}", PRESETS.join(", ")),
        )
    })?;
    let table: toml::Table = toml::from_str(text)
        .map_err(|e| CasterError::new(ErrorCode::Internal, format!("preset {name} does not parse: {e}")))?;
    serde_json::to_value(table)
        .map_err(|e| CasterError::new(ErrorCode::Internal, format!("preset {name} is not JSON: {e}")))
}

/// Every variable the `init` templates use, for project `id`: the defaults of architecture §4.1, taken from
/// `ProjectConfig::default()` so the two cannot drift, overlaid with the values of preset `preset_name`
/// (`gate`, `lane`, `merge`). `rules` is empty and `gate.verify_sha8` is unset: the caller adds them.
pub fn init_ctx(preset_name: &str, id: &str) -> Result<TemplateCtx, CasterError> {
    let p = preset(preset_name)?;
    let defaults = serde_json::to_value(ProjectConfig::default())
        .map_err(|e| CasterError::new(ErrorCode::Internal, format!("the config defaults are not JSON: {e}")))?;
    // A section of the defaults, with the preset's keys of the same section laid over it.
    let section = |name: &str| -> Value {
        let mut out = defaults.get(name).cloned().unwrap_or_else(|| json!({}));
        if let (Some(base), Some(over)) = (out.as_object_mut(), p.get(name).and_then(Value::as_object)) {
            for (k, v) in over {
                base.insert(k.clone(), v.clone());
            }
        }
        out
    };
    let mut project = section("project");
    project["id"] = json!(id);
    project["name"] = json!(id);
    // The `en` markers; callers rendering for an owner pass the project's own locale.
    let mut locale = Locale::default();
    locale.tag = "en".into();
    locale.question = "Question".into();
    locale.context = "Context".into();
    locale.options = "Options".into();
    locale.default = "Default".into();
    locale.blocks = "Blocks".into();
    locale.source = "Source".into();
    locale.answer = "Answer".into();
    Ok(TemplateCtx::new()
        .with("version", json!(VERSION))
        .with("preset", json!(preset_name))
        .with("project", project)
        .with("git", section("git"))
        .with("gate", section("gate"))
        .with("lane", section("lane"))
        .with("merge", section("merge"))
        .with("brief", section("brief"))
        .with("paths", section("paths"))
        .with("rules", json!([]))
        .with("lfs", json!(false))
        .with("own_eol", json!([]))
        .with("locale", serde_json::to_value(locale).unwrap_or_else(|_| json!({})))
        .with("auto_compact_window", Value::Null))
}

/// The plugin files generated from `templates/plugin/`: the contract skills (`brief`, `lane-contract`,
/// `review-contract`), and the agents that carry the same contract inline while fact V2 is
/// unverified (architecture §16, §20). Each entry is a path under `plugin/` and its content; a test fails when
/// the committed file differs, and the `render` example rewrites them.
pub fn plugin_files() -> Result<Vec<(String, String)>, CasterError> {
    let ctx = TemplateCtx::new().with("version", json!(VERSION));
    list(PLUGIN_PREFIX)
        .into_iter()
        .map(|name| {
            let out = output_name(name.strip_prefix(PLUGIN_PREFIX).unwrap_or(name)).to_string();
            render(name, &ctx).map(|text| (out, text))
        })
        .collect()
}

/// The prefix of the templates of the plugin's agents (`plugin/agents/<name>.md.j2`).
pub const AGENTS_PREFIX: &str = "plugin/agents/";

/// The prefix of the engine's step contracts (`engine/<kind>.md.j2`, docs/design/engine.md §3.3).
pub const ENGINE_CONTRACTS_PREFIX: &str = "engine/";

/// The `tools:` of a plugin agent's frontmatter (`plugin/agents/<name>.md.j2`), in order: the tools a headless
/// step of that role may use (`--allowedTools`, docs/design/engine.md §3.3). `NOT_FOUND` for an agent with no
/// template; `INTERNAL` for one whose frontmatter lists no tools.
pub fn agent_tools(name: &str) -> Result<Vec<String>, CasterError> {
    let file = format!("{AGENTS_PREFIX}{name}.md.j2");
    let text = source(&file).ok_or_else(|| {
        CasterError::new(
            ErrorCode::NotFound,
            format!("no plugin agent template named {name} ({file})"),
        )
    })?;
    let text = text.replace("\r\n", "\n");
    let tools: Vec<String> = text
        .strip_prefix("---\n")
        .and_then(|rest| rest.split("\n---").next())
        .and_then(|front| front.lines().find_map(|l| l.strip_prefix("tools:")))
        .unwrap_or_default()
        .split(',')
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect();
    if tools.is_empty() {
        return Err(CasterError::new(
            ErrorCode::Internal,
            format!("the frontmatter of {file} lists no tools"),
        ));
    }
    Ok(tools)
}

/// The contract of an engine step of `kind` (`build`, `review` or `brief`), rendered from
/// `engine/<kind>.md.j2`.
pub fn engine_contract(kind: &str) -> Result<String, CasterError> {
    render(
        &format!("{ENGINE_CONTRACTS_PREFIX}{kind}.md.j2"),
        &TemplateCtx::new().with("version", json!(VERSION)),
    )
}

/// The most characters a contract with a specialist block may have, the engine contract included.
pub const SPECIALIST_CONTRACT_MAX_CHARS: usize = 8_000;

/// The most characters of the owner notes a specialist block quotes.
pub const SPECIALIST_NOTES_MAX_CHARS: usize = 2_000;

/// The template of the specialist block, appended after the engine contract.
const SPECIALIST_BLOCK_TEMPLATE: &str = "engine/specialist-block.md.j2";

/// What the specialist block of one step is rendered from: plain data, read by the caller from the specialist's
/// canon at the integration head (docs/design/specialists.md §3.5). Build it with `Default` and field assignment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SpecialistBlock {
    /// A control step (a baseline rebuilt without the block) gets the plain engine contract.
    pub control: bool,
    /// The charter's never-list, one line per item. Never cut.
    pub never_list: Vec<String>,
    /// The charter's no-penalty exit: what the step does when it cannot do the work within the rules. Never cut.
    pub no_penalty_exit: String,
    /// The standards index, one line per standard. The second least essential part: cut from the end when the
    /// contract is over budget.
    pub standards_index: Vec<String>,
    /// The class's required items, one line each: the engine's are `` `<item>`: "<label>" ``, read from the
    /// specialist's exam (`caster.exam/1`) at the integration head for a slice with a class. Empty: the template
    /// omits the section. Cut from the end before the standards.
    pub required_items: Vec<String>,
    /// The owner's notes, quoted as data and cut to [`SPECIALIST_NOTES_MAX_CHARS`]; the first part to give way
    /// when the contract is over budget.
    pub owner_notes: String,
    /// The contract nonce (SP2.c); empty for none.
    pub nonce: String,
}

/// One line of an item: whitespace runs become one space, so an item can neither start a heading nor end a list.
fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The first `max` characters of `s`, with a mark when something was cut; at most `max` characters in all.
fn cut_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    const MARK: &str = "
[cut]";
    let keep = max.saturating_sub(MARK.chars().count());
    let head: String = s.chars().take(keep).collect();
    format!("{}{MARK}", head.trim_end())
}

/// The code fence that quotes `notes`: longer than any backtick run inside, so a note cannot close it.
fn fence_for(notes: &str) -> String {
    let (mut run, mut longest) = (0usize, 0usize);
    for c in notes.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    "`".repeat((longest + 1).max(3))
}

/// The contract of an engine step of `kind` for a specialist: [`engine_contract`], then a block with the
/// charter's never-list and no-penalty exit first, the standards index, the class's required items, the owner's
/// notes quoted as data and the nonce (docs/design/specialists.md §3.5). A control step gets the plain contract.
///
/// The budget is [`SPECIALIST_CONTRACT_MAX_CHARS`] characters in all, enforced here and not in the template. The
/// notes are cut to [`SPECIALIST_NOTES_MAX_CHARS`] first; over budget, the notes give way first, then the
/// required items, then the standards, each from the end. The never-list and the exit are never cut: when they
/// do not fit, that is an error (`USAGE`), never a silently shorter rule.
pub fn specialist_contract(kind: &str, block: &SpecialistBlock) -> Result<String, CasterError> {
    let base = engine_contract(kind)?;
    if block.control {
        return Ok(base);
    }
    let never: Vec<String> = block
        .never_list
        .iter()
        .map(|s| one_line(s))
        .filter(|s| !s.is_empty())
        .collect();
    let exit = one_line(&block.no_penalty_exit);
    if never.is_empty() || exit.is_empty() {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "a specialist contract needs the charter's never-list and no-penalty exit",
        ));
    }
    let mut standards: Vec<String> = block
        .standards_index
        .iter()
        .map(|s| one_line(s))
        .filter(|s| !s.is_empty())
        .collect();
    let mut required: Vec<String> = block
        .required_items
        .iter()
        .map(|s| one_line(s))
        .filter(|s| !s.is_empty())
        .collect();
    let notes = block.owner_notes.replace(
        "

", "
",
    );
    let mut notes = cut_chars(notes.trim(), SPECIALIST_NOTES_MAX_CHARS);
    let nonce = one_line(&block.nonce);
    loop {
        let ctx = TemplateCtx::new()
            .with("never", json!(never))
            .with("exit", json!(exit))
            .with("standards", json!(standards))
            .with("required", json!(required))
            .with("notes", json!(notes))
            .with("fence", json!(fence_for(&notes)))
            .with("nonce", json!(nonce));
        let out = format!(
            "{}
{}",
            base.trim_end(),
            render(SPECIALIST_BLOCK_TEMPLATE, &ctx)?
        );
        let over = out.chars().count().saturating_sub(SPECIALIST_CONTRACT_MAX_CHARS);
        if over == 0 {
            return Ok(out);
        }
        if !notes.is_empty() {
            let len = notes.chars().count();
            notes = if len <= over + 7 {
                String::new()
            } else {
                cut_chars(&notes, len - over)
            };
        } else if required.pop().is_some() || standards.pop().is_some() {
            continue;
        } else {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!(
                    "the charter's never-list and no-penalty exit do not fit the {SPECIALIST_CONTRACT_MAX_CHARS}-character contract by {over}"
                ),
            ));
        }
    }
}

/// Quotes a string for POSIX sh as one single-quoted word.
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// A path or argument as one word of a command line that sh, cmd.exe and PowerShell all read the same way, for
/// a vendor config whose command runs through a shell caster does not choose. Backslashes become forward
/// slashes, which Windows accepts in paths and no shell treats as an escape; a word of plain characters stays
/// bare, and one with spaces or other characters is double-quoted. `None` when the word is empty or holds a
/// character that some shell expands or ends the word at inside double quotes (`"`, `$`, `` ` ``, `%`, `!`, a
/// control character).
pub fn shell_word(s: &str) -> Option<String> {
    let w = s.replace('\\', "/");
    if w.is_empty() || w.chars().any(|c| c.is_control() || "\"$`%!".contains(c)) {
        return None;
    }
    if w.chars().all(|c| c.is_ascii_alphanumeric() || "_./:+=@,-".contains(c)) {
        Some(w)
    } else {
        Some(format!("\"{w}\""))
    }
}

/// A `.gitattributes` pattern for a path relative to the repository root, followed by `suffix` (`/**` for
/// everything under a directory). The pattern is anchored with a leading `/`, so a file of the same name in a
/// subdirectory does not match. Backslashes become `/`, glob characters in the path are escaped, and a pattern
/// with whitespace or a `"` is C-quoted, as gitattributes(5) reads it.
pub fn attr_pattern(path: &str, suffix: &str) -> String {
    let p = path.replace('\\', "/");
    let p = p.trim_start_matches("./").trim_matches('/');
    let mut out = String::from("/");
    for c in p.chars() {
        if "*?[".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out.push_str(suffix);
    if out.chars().any(|c| c.is_whitespace() || c == '"') {
        format!("\"{}\"", out.replace('\\', r"\\").replace('"', "\\\""))
    } else {
        out
    }
}

/// A sh `case` pattern (`a|b`) that matches what the globs match, `*` crossing `/` as in the gate's globs.
/// `**/` stands for no directory or any directories, so `src/**/x` gives `src/x|src/*/x`; characters that are
/// not glob syntax are escaped.
pub fn case_pattern(globs: &[String]) -> String {
    let mut alts: Vec<String> = Vec::new();
    for g in globs {
        for variant in expand_double_star(g) {
            let p = escape_case(&variant);
            if !p.is_empty() && !alts.contains(&p) {
                alts.push(p);
            }
        }
    }
    alts.join("|")
}

/// The variants of a glob with each `**/` read as "no directory" and as "any directories", and `**` as `*`.
fn expand_double_star(glob: &str) -> Vec<String> {
    match glob.find("**/") {
        None => vec![glob.replace("**", "*")],
        Some(at) => {
            let head = glob[..at].replace("**", "*");
            expand_double_star(&glob[at + 3..])
                .into_iter()
                .flat_map(|t| [format!("{head}{t}"), format!("{head}*/{t}")])
                .collect()
        }
    }
}

fn escape_case(p: &str) -> String {
    let mut out = String::with_capacity(p.len());
    for c in p.chars() {
        if c.is_ascii_alphanumeric() || "*?[]!/._-+,@%^:=~".contains(c) {
            out.push(c);
        } else {
            out.push('\\');
            out.push(c);
        }
    }
    out
}

/// A value as an inline TOML value (`"a"`, `["a", "b"]`, `30`).
fn to_toml(v: &minijinja::Value) -> Result<String, minijinja::Error> {
    let bad = || minijinja::Error::new(ErrorKind::InvalidOperation, "the value cannot be written as TOML");
    let json = serde_json::to_value(v).map_err(|_| bad())?;
    if json.is_null() {
        return Err(bad());
    }
    let t = toml::Value::try_from(json).map_err(|_| bad())?;
    Ok(t.to_string())
}

fn normalize(name: &str) -> String {
    let n = name.replace('\\', "/");
    n.strip_prefix("templates/").unwrap_or(&n).to_string()
}

/// LF line endings, except CRLF for Windows batch files.
fn finish(name: &str, out: String) -> String {
    let lf = out.replace("\r\n", "\n");
    if output_name(name).ends_with(".cmd") {
        lf.replace('\n', "\r\n")
    } else {
        lf
    }
}

/// Every embedded file by name, partials included. Dotfiles (`.keep`) are not templates.
fn catalog() -> &'static BTreeMap<String, &'static str> {
    static CATALOG: OnceLock<BTreeMap<String, &'static str>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let mut files = Vec::new();
        collect(&TEMPLATES, &mut files);
        files
            .into_iter()
            .filter_map(|f| {
                let name = f.path().to_str()?.replace('\\', "/");
                let base = name.rsplit('/').next().unwrap_or(&name);
                if base.starts_with('.') {
                    return None;
                }
                Some((name, f.contents_utf8()?))
            })
            .collect()
    })
}

fn collect(dir: &'static Dir<'static>, out: &mut Vec<&'static File<'static>>) {
    out.extend(dir.files());
    for d in dir.dirs() {
        collect(d, out);
    }
}

fn environment() -> &'static Environment<'static> {
    static ENV: OnceLock<Environment<'static>> = OnceLock::new();
    ENV.get_or_init(|| {
        let mut env = Environment::new();
        env.set_undefined_behavior(UndefinedBehavior::Strict);
        let syntax = SyntaxConfig::builder()
            .trim_blocks(true)
            .lstrip_blocks(true)
            .keep_trailing_newline(true)
            .build()
            .unwrap_or_default();
        env.set_syntax(syntax);
        env.set_loader(|name| Ok(source(name).map(str::to_string)));
        env.add_filter("sh_quote", |s: String| sh_quote(&s));
        env.add_filter("shell_word", |s: String| {
            shell_word(&s).ok_or_else(|| {
                minijinja::Error::new(
                    ErrorKind::InvalidOperation,
                    format!("{s:?} cannot be one word of a command line for every shell"),
                )
            })
        });
        env.add_filter("case_pattern", |globs: Vec<String>| case_pattern(&globs));
        env.add_filter("attr_pattern", |path: String, suffix: Option<String>| {
            attr_pattern(&path, suffix.as_deref().unwrap_or(""))
        });
        env.add_filter("toml", |v: minijinja::Value| to_toml(&v));
        env
    })
}

mod specialist;
pub use specialist::*;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod plugin_tests;
