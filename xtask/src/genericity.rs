//! `xtask genericity`: the genericity gate (architecture §18).
//!
//! The repository holds only `fixtures/genericity.sha256`, the SHA-256 of each denied term, lowercased. A
//! file is cut into alphanumeric tokens (also split at camelCase and letter/digit boundaries), and every run
//! of 1 to 4 consecutive tokens is hashed, joined by a space, a hyphen, an underscore, a dot, a slash or
//! nothing, so multi-word terms match as token sequences. A hit prints the file, the line and the first 8 hex
//! digits of the matched hash: never a term and never the matched text.
//!
//! The path of every scanned file is checked as well as its contents, so a denied term in a directory or file
//! name is a hit too. A path hit is reported as line 0. It is the one hit whose output shows the matched text,
//! because the path it prints is the offending text; the repository's own file listing shows it anyway.
//!
//! Modes:
//! - full tree (default): every file `git ls-files` lists, read from the working tree; `--untracked` adds the
//!   untracked files that are not ignored. Paths matching a glob in `fixtures/genericity-exempt.txt` are
//!   skipped, name and contents (a temporary list that slice I1b empties). A tracked file deleted from the
//!   working tree still has its path checked.
//! - `--staged`: the staged blobs only (added, copied, modified or type-changed), read from the index, for the
//!   pre-commit hook. The exemption list never applies here.
//!
//! More plain terms can come from a file named by `--terms` or by the `CASTER_GENERICITY_TERMS` variable
//! (a CI secret); they are lowercased and hashed in memory.
//!
//! Exit codes: 0 clean, 1 hits, 2 the scan could not run (missing hash file, git failure). It fails closed.

use anyhow::{Context, Result, anyhow, bail};
use globset::{GlobSet, GlobSetBuilder};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};

/// The hash list, relative to the repository root.
pub const HASH_FILE: &str = "fixtures/genericity.sha256";
/// The temporary exemption list, relative to the repository root.
pub const EXEMPT_FILE: &str = "fixtures/genericity-exempt.txt";
/// The variable that names a file of extra plain terms.
pub const TERMS_VAR: &str = "CASTER_GENERICITY_TERMS";
/// The longest token sequence a term may span.
pub const MAX_WORDS: usize = 4;
/// How the tokens of a multi-word term may be joined in the term's own spelling.
pub const JOINERS: &[&str] = &[" ", "-", "_", ".", "/", ""];

/// `xtask genericity` arguments.
#[derive(Debug, Clone, Default, clap::Args)]
pub struct GenericityArgs {
    /// Scan only the staged blobs (for the pre-commit hook). The exemption list does not apply.
    #[arg(long)]
    pub staged: bool,
    /// Also scan untracked files that are not ignored (full-tree mode only).
    #[arg(long, conflicts_with = "staged")]
    pub untracked: bool,
    /// The repository to scan; defaults to the git top level of the current directory.
    #[arg(long, value_name = "DIR")]
    pub root: Option<PathBuf>,
    /// The hash list; defaults to this workspace's `fixtures/genericity.sha256`.
    #[arg(long, value_name = "FILE")]
    pub hashes: Option<PathBuf>,
    /// A file of extra plain terms, one per line; defaults to the file named by `CASTER_GENERICITY_TERMS`.
    #[arg(long, value_name = "FILE")]
    pub terms: Option<PathBuf>,
}

/// The denied terms, as SHA-256 digests.
#[derive(Debug, Clone, Default)]
pub struct Denylist {
    hashes: HashSet<[u8; 32]>,
}

impl Denylist {
    /// Parses a hash list: one 64-digit hex SHA-256 per line; blank lines and `#` comments are ignored.
    pub fn from_hash_list(text: &str) -> Result<Self> {
        let mut d = Self::default();
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let bytes = hex::decode(line).map_err(|_| anyhow!("line {}: not a hex SHA-256", n + 1))?;
            let digest: [u8; 32] = bytes.try_into().map_err(|_| anyhow!("line {}: not 32 bytes", n + 1))?;
            d.hashes.insert(digest);
        }
        Ok(d)
    }

    /// Adds plain terms, one per line (blank lines and `#` comments ignored), lowercased and hashed.
    pub fn add_terms(&mut self, text: &str) {
        for line in text.lines() {
            let term = line.trim();
            if !term.is_empty() && !term.starts_with('#') {
                self.hashes.insert(digest(&term.to_lowercase()));
            }
        }
    }

    pub fn len(&self) -> usize {
        self.hashes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.hashes.is_empty()
    }

    fn contains(&self, d: &[u8; 32]) -> bool {
        self.hashes.contains(d)
    }
}

fn digest(s: &str) -> [u8; 32] {
    Sha256::digest(s.as_bytes()).into()
}

/// One hit: a line of a file, or its path, contains a denied term.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Hit {
    pub path: String,
    /// The 1-based line, or 0 when the path itself holds the term.
    pub line: usize,
    /// The first 8 hex digits of the denied term's hash.
    pub hash_prefix: String,
}

/// Splits an alphanumeric run at camelCase and letter/digit boundaries: `HTTPServer2x` gives `HTTP`, `Server`,
/// `2`, `x`. A run without boundaries is one part.
fn split_parts(run: &str) -> Vec<&str> {
    let chars: Vec<(usize, char)> = run.char_indices().collect();
    let mut parts = Vec::new();
    let mut start = 0;
    for i in 1..chars.len() {
        let (pos, c) = chars[i];
        let prev = chars[i - 1].1;
        let next = chars.get(i + 1).map(|(_, c)| *c);
        let boundary = (prev.is_lowercase() && c.is_uppercase())
            || (prev.is_alphabetic() != c.is_alphabetic())
            || (prev.is_uppercase() && c.is_uppercase() && next.is_some_and(char::is_lowercase));
        if boundary {
            parts.push(&run[start..pos]);
            start = pos;
        }
    }
    parts.push(&run[start..]);
    parts
}

/// The lowercased tokens of a text with their 1-based line numbers.
fn tokens(text: &str) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        for run in line.split(|c: char| !c.is_alphanumeric()).filter(|r| !r.is_empty()) {
            for part in split_parts(run) {
                out.push((part.to_lowercase(), n + 1));
            }
        }
    }
    out
}

/// Scans one text. Returns `(line, hash prefix)` for each hit, one per line and term.
pub fn scan_text(deny: &Denylist, text: &str) -> Vec<(usize, String)> {
    if deny.is_empty() {
        return Vec::new();
    }
    let toks = tokens(text);
    let mut memo: HashMap<String, Option<[u8; 32]>> = HashMap::new();
    let mut hits = BTreeSet::new();
    let mut candidate = String::new();
    for i in 0..toks.len() {
        for words in 1..=MAX_WORDS.min(toks.len() - i) {
            let window = &toks[i..i + words];
            let joiners: &[&str] = if words == 1 { &[""] } else { JOINERS };
            for joiner in joiners {
                candidate.clear();
                for (k, (tok, _)) in window.iter().enumerate() {
                    if k > 0 {
                        candidate.push_str(joiner);
                    }
                    candidate.push_str(tok);
                }
                let found = match memo.get(candidate.as_str()) {
                    Some(found) => *found,
                    None => {
                        let d = digest(&candidate);
                        let found = deny.contains(&d).then_some(d);
                        memo.insert(candidate.clone(), found);
                        found
                    }
                };
                if let Some(d) = found {
                    hits.insert((window[0].1, hex::encode(&d[..4])));
                }
            }
        }
    }
    hits.into_iter().collect()
}

/// Scans a repository-relative path, `/`-separated. Returns `(0, hash prefix)` for each hit: line 0 marks the
/// path itself.
pub fn scan_path(deny: &Denylist, path: &str) -> Vec<(usize, String)> {
    let hits: BTreeSet<String> = scan_text(deny, path).into_iter().map(|(_, prefix)| prefix).collect();
    hits.into_iter().map(|prefix| (0, prefix)).collect()
}

/// Glob patterns from the exemption file: one per line, `#` comments and blank lines ignored.
pub fn exemptions(text: &str) -> Result<GlobSet> {
    let mut b = GlobSetBuilder::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let glob = globset::GlobBuilder::new(line)
            .literal_separator(true)
            .build()
            .with_context(|| format!("{EXEMPT_FILE} line {}: bad glob", n + 1))?;
        b.add(glob);
    }
    Ok(b.build()?)
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default()
}

fn git(root: &Path) -> Command {
    let mut c = Command::new("git");
    c.current_dir(root)
        .args(["-c", "core.quotePath=false", "--no-optional-locks"])
        .env("LC_ALL", "C")
        .env("GIT_TERMINAL_PROMPT", "0");
    c
}

fn git_out(root: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let out = git(root)
        .args(args)
        .stderr(Stdio::piped())
        .output()
        .context("cannot run git")?;
    if !out.status.success() {
        bail!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(out.stdout)
}

fn nul_list(bytes: &[u8]) -> Vec<String> {
    bytes
        .split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| String::from_utf8_lossy(s).into_owned())
        .collect()
}

/// The repository top level of `dir`.
pub fn toplevel(dir: &Path) -> Result<PathBuf> {
    let out = git_out(dir, &["rev-parse", "--show-toplevel"])?;
    Ok(PathBuf::from(String::from_utf8_lossy(&out).trim()))
}

/// The files of the full-tree scan, repository-relative with `/` separators.
pub fn tree_files(root: &Path, untracked: bool) -> Result<Vec<String>> {
    let mut args = vec!["ls-files", "-z", "--cached"];
    if untracked {
        args.extend(["--others", "--exclude-standard"]);
    }
    let files: BTreeSet<String> = nul_list(&git_out(root, &args)?).into_iter().collect();
    Ok(files.into_iter().collect())
}

/// The staged blobs: `(path, blob id)` for every added, copied, modified or type-changed index entry.
pub fn staged_blobs(root: &Path) -> Result<Vec<(String, String)>> {
    let raw = git_out(
        root,
        &[
            "diff",
            "--cached",
            "--raw",
            "-z",
            "--no-renames",
            "--no-abbrev",
            "--diff-filter=ACMT",
        ],
    )?;
    let fields = nul_list(&raw);
    let mut out = Vec::new();
    let mut it = fields.into_iter();
    while let Some(meta) = it.next() {
        let path = it.next().ok_or_else(|| anyhow!("git diff --raw: missing path"))?;
        // ":<old mode> <new mode> <old id> <new id> <status>"
        let cols: Vec<&str> = meta.trim_start_matches(':').split(' ').collect();
        let (mode, id) = match cols.as_slice() {
            [_, mode, _, id, _] => (*mode, *id),
            _ => bail!("git diff --raw: unexpected line"),
        };
        if mode == "160000" {
            continue; // a submodule commit, not a blob
        }
        out.push((path, id.to_string()));
    }
    Ok(out)
}

/// Reads blobs through one `git cat-file --batch`.
fn read_blobs(root: &Path, ids: &[String]) -> Result<Vec<Vec<u8>>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut child = git(root)
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("cannot run git cat-file")?;
    let mut stdin = child.stdin.take().ok_or_else(|| anyhow!("git cat-file: no stdin"))?;
    let request: String = ids.iter().map(|id| format!("{id}\n")).collect();
    let writer = std::thread::spawn(move || stdin.write_all(request.as_bytes()));
    let mut reader = BufReader::new(child.stdout.take().ok_or_else(|| anyhow!("git cat-file: no stdout"))?);
    let mut blobs = Vec::with_capacity(ids.len());
    for id in ids {
        let mut header = String::new();
        reader.read_line(&mut header)?;
        let cols: Vec<&str> = header.split_whitespace().collect();
        let size: usize = match cols.as_slice() {
            [_, "blob", size] => size.parse()?,
            _ => bail!("git cat-file: cannot read blob {id}"),
        };
        let mut body = vec![0u8; size];
        reader.read_exact(&mut body)?;
        let mut newline = [0u8; 1];
        reader.read_exact(&mut newline)?;
        blobs.push(body);
    }
    writer.join().map_err(|_| anyhow!("git cat-file: writer panicked"))??;
    child.wait()?;
    Ok(blobs)
}

fn load_denylist(args: &GenericityArgs, env_terms: Option<PathBuf>) -> Result<Denylist> {
    let hash_file = args.hashes.clone().unwrap_or_else(|| workspace_root().join(HASH_FILE));
    let text = std::fs::read_to_string(&hash_file)
        .with_context(|| format!("cannot read the hash list {}", hash_file.display()))?;
    let mut deny = Denylist::from_hash_list(&text).with_context(|| format!("{}", hash_file.display()))?;
    if let Some(terms) = args.terms.clone().or(env_terms) {
        let text = std::fs::read_to_string(&terms).context("cannot read the extra terms file")?;
        deny.add_terms(&text);
    }
    if deny.is_empty() {
        bail!("the denylist is empty");
    }
    Ok(deny)
}

/// The result of a scan.
#[derive(Debug, Clone, Default)]
pub struct Report {
    /// The number of denied terms (hashes) scanned for.
    pub terms: usize,
    pub scanned: usize,
    pub exempt: usize,
    pub hits: Vec<Hit>,
}

/// Runs a scan.
pub fn scan(args: &GenericityArgs, env_terms: Option<PathBuf>) -> Result<Report> {
    let deny = load_denylist(args, env_terms)?;
    let root = match &args.root {
        Some(r) => toplevel(r)?,
        None => toplevel(&std::env::current_dir()?)?,
    };
    let mut report = Report {
        terms: deny.len(),
        ..Report::default()
    };
    // The path is always checked; the contents when there are any (`None`: deleted from the working tree).
    let check = |path: &str, bytes: Option<&[u8]>, report: &mut Report| {
        let mut hits = scan_path(&deny, path);
        if let Some(bytes) = bytes {
            report.scanned += 1;
            hits.extend(scan_text(&deny, &String::from_utf8_lossy(bytes)));
        }
        for (line, hash_prefix) in hits {
            report.hits.push(Hit {
                path: path.to_string(),
                line,
                hash_prefix,
            });
        }
    };
    if args.staged {
        let staged = staged_blobs(&root)?;
        let ids: Vec<String> = staged.iter().map(|(_, id)| id.clone()).collect();
        for ((path, _), bytes) in staged.iter().zip(read_blobs(&root, &ids)?) {
            check(path, Some(&bytes), &mut report);
        }
    } else {
        let exempt = match std::fs::read_to_string(root.join(EXEMPT_FILE)) {
            Ok(text) => exemptions(&text)?,
            Err(_) => GlobSet::empty(),
        };
        for path in tree_files(&root, args.untracked)? {
            if exempt.is_match(&path) {
                report.exempt += 1;
                continue;
            }
            match std::fs::read(root.join(&path)) {
                Ok(bytes) => check(&path, Some(&bytes), &mut report),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => check(&path, None, &mut report),
                Err(e) => return Err(e).with_context(|| format!("cannot read {path}")),
            }
        }
    }
    report.hits.sort();
    Ok(report)
}

/// The `xtask genericity` entry point.
pub fn run(args: &GenericityArgs) -> ExitCode {
    let env_terms = std::env::var_os(TERMS_VAR).filter(|v| !v.is_empty()).map(PathBuf::from);
    match scan(args, env_terms) {
        Ok(report) => {
            for h in &report.hits {
                let place = if h.line == 0 { " in the path" } else { "" };
                println!("{}:{}: denied term{place} (sha256 {})", h.path, h.line, h.hash_prefix);
            }
            let mode = if args.staged { "staged blobs" } else { "files" };
            println!(
                "genericity: {} {mode} scanned for {} terms, {} exempt, {} hit(s)",
                report.scanned,
                report.terms,
                report.exempt,
                report.hits.len()
            );
            if report.hits.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Err(e) => {
            eprintln!("genericity: {e:#}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deny(terms: &str) -> Denylist {
        let mut d = Denylist::default();
        d.add_terms(terms);
        d
    }

    #[test]
    fn genericity_splits_camel_case_and_digits() {
        assert_eq!(split_parts("HTTPServer2x"), ["HTTP", "Server", "2", "x"]);
        assert_eq!(split_parts("zorblaxConfig"), ["zorblax", "Config"]);
        assert_eq!(split_parts("plain"), ["plain"]);
    }

    #[test]
    fn genericity_matches_whole_tokens_only() {
        let d = deny("zorblax");
        assert_eq!(scan_text(&d, "a\nuse zorblax here").len(), 1);
        assert_eq!(scan_text(&d, "ZORBLAX")[0].0, 1);
        assert_eq!(
            scan_text(&d, "ZorblaxConfig and zorblax_dir").len(),
            1,
            "one hit per line"
        );
        assert!(scan_text(&d, "zorblaxian").is_empty(), "a longer token is another word");
        assert!(scan_text(&d, "zorblaxes zorbla").is_empty());
    }

    #[test]
    fn genericity_matches_multi_word_terms_in_any_joining() {
        for term in ["quux zork", "quux-zork", "quuxzork"] {
            let d = deny(term);
            for text in ["the Quux Zork team", "quux-zork", "quux_zork", "QuuxZork", "quux.zork"] {
                assert_eq!(scan_text(&d, text).len(), 1, "{term} in {text}");
            }
        }
        assert!(scan_text(&deny("quux zork"), "quux and zork").is_empty());
    }

    #[test]
    fn genericity_reports_the_hash_prefix_not_the_term() {
        let d = deny("zorblax");
        let (_, prefix) = &scan_text(&d, "zorblax")[0];
        assert_eq!(prefix, &hex::encode(&digest("zorblax")[..4]));
        assert!(!prefix.contains("zorblax"));
    }

    #[test]
    fn genericity_scans_paths_as_line_zero() {
        let d = deny("zorblax");
        let prefix = hex::encode(&digest("zorblax")[..4]);
        assert_eq!(scan_path(&d, "crates/zorblax/src/x.rs"), [(0, prefix.clone())]);
        assert_eq!(scan_path(&d, "fixtures/ZorblaxNotes.toml"), [(0, prefix.clone())]);
        assert_eq!(
            scan_path(&d, "zorblax/zorblax.rs"),
            [(0, prefix)],
            "one hit per path and term"
        );
        assert!(scan_path(&d, "crates/zorblaxian/x.rs").is_empty());
        assert_eq!(scan_path(&deny("quux zork"), "docs/quux/zork.md").len(), 1);
    }

    #[test]
    fn genericity_hash_list_rejects_bad_lines() {
        let good = hex::encode(digest("zorblax"));
        let d = Denylist::from_hash_list(&format!("# comment\n\n{}\n", good.to_uppercase())).unwrap();
        assert_eq!(d.len(), 1);
        assert!(Denylist::from_hash_list("not hex").is_err());
        assert!(Denylist::from_hash_list("abcd").is_err());
    }

    #[test]
    fn genericity_exemption_globs_respect_separators() {
        let set = exemptions("# temporary\ncrates/legacy/**\ndocs/*.txt\n").unwrap();
        assert!(set.is_match("crates/legacy/src/main.rs"));
        assert!(set.is_match("docs/a.txt"));
        assert!(!set.is_match("docs/sub/a.txt"));
        assert!(!set.is_match("crates/other/src/main.rs"));
    }
}
