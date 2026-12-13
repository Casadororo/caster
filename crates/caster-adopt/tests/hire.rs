//! The hire draft loader (SP9.a, docs/design/specialists.md §6.1): a draft directory read into the config block and
//! the directory skeleton, validated with `CFG030`-`CFG035`, never written.

use caster_adopt::{DRAFT_FILE_MAX_BYTES, load_hire_draft, validate_hire_draft};
use caster_contracts::ErrorCode;
use caster_contracts::config::{ProjectConfig, SpecialistClass, SpecialistSection};
use caster_templates::{SPECIALIST_KINDS, specialist_template};
use std::path::Path;

fn alpha() -> SpecialistSection {
    let mut s = SpecialistSection::default();
    s.name = "Alpha".into();
    s.scope = "One area of the project.".into();
    s.charter = "ALP0".into();
    s.owns = vec!["src/alpha/**".into()];
    let mut c = SpecialistClass::default();
    c.sample = 0.5;
    c.paths = vec!["src/alpha/core/**".into()];
    s.classes.insert("core".into(), c);
    s
}

/// A project with the Head only.
fn base() -> ProjectConfig {
    let mut head = SpecialistSection::default();
    head.name = "Head".into();
    head.slices = vec!["F*".into(), "H*".into()];
    head.charter = "HQ0".into();
    head.owns = vec!["src/core/**".into()];
    let mut cfg = ProjectConfig::default();
    cfg.specialists.insert("head".into(), head);
    cfg.schema = cfg.schema_needed();
    cfg
}

fn put(dir: &Path, rel: &str, text: &str) {
    let p = dir.join(rel);
    std::fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
    std::fs::write(p, text).expect("write");
}

/// A draft of `section` from the template `kind`: the block and `hire.toml` only.
fn draft_of(kind: &str, section: &SpecialistSection) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let block = specialist_template(kind, "alpha", section)
        .expect("template")
        .config_block;
    put(dir.path(), "specialist.toml", &block);
    put(dir.path(), "hire.toml", &format!("template = \"{kind}\"\n"));
    dir
}

/// Every file under `dir` with its bytes, sorted.
fn tree(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(d).expect("read_dir") {
            let p = e.expect("entry").path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push((
                    p.strip_prefix(dir)
                        .expect("inside")
                        .to_string_lossy()
                        .replace('\\', "/"),
                    std::fs::read(&p).expect("read"),
                ));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn specialist_template_config_block_parses_and_passes_cfg030_035() {
    for kind in SPECIALIST_KINDS {
        let dir = draft_of(kind, &alpha());
        let draft = load_hire_draft(dir.path(), "alpha").unwrap_or_else(|e| panic!("{kind}: {e}"));
        // The block, put in a config file, is a project config the way the owner's caster.toml holds it.
        let text = format!("schema = 2\n\n{}", draft.config_block);
        let parsed: ProjectConfig = toml::from_str(&text).unwrap_or_else(|e| panic!("{kind}: {e}"));
        assert_eq!(parsed.specialists["alpha"], draft.section);
        let findings = validate_hire_draft(&draft, &base()).expect("validates");
        assert!(findings.is_empty(), "{kind}: {findings:?}");
    }
}

#[test]
fn hire_draft_loads_its_files_and_fills_the_rest_from_the_template() {
    let dir = draft_of("basic", &alpha());
    put(dir.path(), "canon/charter.md", "# Charter: written by the draft\n");
    put(dir.path(), "research/dossier.md", "# Dossier\n");
    let before = tree(dir.path());
    let draft = load_hire_draft(dir.path(), "alpha").expect("loads");
    assert_eq!(tree(dir.path()), before, "the loader writes nothing");

    assert_eq!(draft.template, "basic");
    let paths: Vec<&str> = draft.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "canon/charter.md",
            "canon/standards.md",
            "proof/exam.toml",
            "proof/rubric.toml",
            "research/dossier.md"
        ]
    );
    assert_eq!(draft.files[0].content, "# Charter: written by the draft\n");
    assert_eq!(
        draft.from_template,
        ["canon/standards.md", "proof/exam.toml", "proof/rubric.toml"]
    );
    assert!(draft.files[1].content.starts_with("# Standards: Alpha"));
    assert_eq!(draft.preparation.slice.len(), 4);

    // A draft's own preparation replaces the template's.
    put(
        dir.path(),
        "slices.toml",
        "[[slice]]\nid = \"ALP0-S1\"\ntitle = \"Only one\"\n",
    );
    let draft = load_hire_draft(dir.path(), "alpha").expect("loads");
    assert_eq!(draft.preparation.slice.len(), 1);
    put(
        dir.path(),
        "slices.toml",
        "[[slice]]\nid = \"OTH0-S1\"\ntitle = \"Another track\"\n",
    );
    assert_eq!(
        load_hire_draft(dir.path(), "alpha").expect_err("a foreign track").code,
        ErrorCode::Usage
    );
}

#[test]
fn hire_draft_validation_reports_what_the_hire_would_break() {
    let mut clash = alpha();
    clash.owns = vec!["src/core/**".into()];
    clash.classes.get_mut("core").expect("class").paths = vec!["src/core/x/**".into()];
    let dir = draft_of("basic", &clash);
    let draft = load_hire_draft(dir.path(), "alpha").expect("loads");
    let ids: Vec<String> = validate_hire_draft(&draft, &base())
        .expect("validates")
        .into_iter()
        .map(|f| f.id)
        .collect();
    assert!(ids.contains(&"CFG030".to_string()), "{ids:?}");

    let mut outside = alpha();
    outside.classes.get_mut("core").expect("class").paths = vec!["docs/elsewhere/**".into()];
    let draft = load_hire_draft(draft_of("visual", &outside).path(), "alpha").expect("loads");
    let ids: Vec<String> = validate_hire_draft(&draft, &base())
        .expect("validates")
        .into_iter()
        .map(|f| f.id)
        .collect();
    assert_eq!(ids, ["CFG033"]);

    // No Head in the project: the hire is refused for it, and a project with the specialist already refuses.
    let draft = load_hire_draft(draft_of("basic", &alpha()).path(), "alpha").expect("loads");
    let ids: Vec<String> = validate_hire_draft(&draft, &ProjectConfig::default())
        .expect("validates")
        .into_iter()
        .map(|f| f.id)
        .collect();
    assert!(ids.contains(&"CFG031".to_string()), "{ids:?}");
    let mut hired = base();
    hired.specialists.insert("alpha".into(), alpha());
    assert_eq!(
        validate_hire_draft(&draft, &hired).expect_err("already hired").code,
        ErrorCode::Usage
    );
}

#[test]
fn hire_draft_loader_refuses_a_malformed_draft() {
    let usage = |dir: &Path, id: &str| load_hire_draft(dir, id).expect_err("refused").code;
    assert_eq!(
        load_hire_draft(Path::new("no/such/draft"), "alpha")
            .expect_err("missing")
            .code,
        ErrorCode::NotFound
    );

    let dir = draft_of("basic", &alpha());
    assert_eq!(usage(dir.path(), "beta"), ErrorCode::Usage, "the block is another ID's");

    std::fs::remove_file(dir.path().join("hire.toml")).expect("rm");
    assert_eq!(usage(dir.path(), "alpha"), ErrorCode::Usage, "no hire.toml");
    put(dir.path(), "hire.toml", "template = \"audio\"\n");
    assert_eq!(usage(dir.path(), "alpha"), ErrorCode::Usage, "an unknown template");
    put(dir.path(), "hire.toml", "template = \"basic\"\nextra = 1\n");
    assert_eq!(usage(dir.path(), "alpha"), ErrorCode::Usage, "an unknown hire key");
    put(dir.path(), "hire.toml", "template = \"basic\"\n");
    assert!(load_hire_draft(dir.path(), "alpha").is_ok());

    let block = std::fs::read_to_string(dir.path().join("specialist.toml")).expect("read");
    put(
        dir.path(),
        "specialist.toml",
        &format!("{block}\n[proof]\nmax_jobs = 2\n"),
    );
    assert_eq!(usage(dir.path(), "alpha"), ErrorCode::Usage, "more than the block");
    put(
        dir.path(),
        "specialist.toml",
        &format!("{block}\n[specialists.beta]\nname = \"B\"\n"),
    );
    assert_eq!(usage(dir.path(), "alpha"), ErrorCode::Usage, "a second specialist");
    put(
        dir.path(),
        "specialist.toml",
        &block.replace("[specialists.alpha]\n", "[specialists.alpha]\nowners = [\"x\"]\n"),
    );
    assert_eq!(usage(dir.path(), "alpha"), ErrorCode::Usage, "an unknown key");
    put(
        dir.path(),
        "specialist.toml",
        &block.replace("name = \"Alpha\"", "name = \" \""),
    );
    assert_eq!(usage(dir.path(), "alpha"), ErrorCode::Usage, "no name");
    put(dir.path(), "specialist.toml", &block);

    put(
        dir.path(),
        "canon/charter.md",
        &"x".repeat(usize::try_from(DRAFT_FILE_MAX_BYTES).expect("fits") + 1),
    );
    assert_eq!(usage(dir.path(), "alpha"), ErrorCode::Usage, "a file over the cap");
    std::fs::write(dir.path().join("canon/charter.md"), [0xff, 0xfe, 0x00]).expect("write");
    assert_eq!(usage(dir.path(), "alpha"), ErrorCode::Usage, "not UTF-8");
    std::fs::remove_file(dir.path().join("canon/charter.md")).expect("rm");
    std::fs::create_dir(dir.path().join("canon/charter.md")).expect("mkdir");
    assert_eq!(
        usage(dir.path(), "alpha"),
        ErrorCode::Usage,
        "a directory in a file's place"
    );
}

/// The exam skeleton each template commits (docs/design/specialists.md §3.3, §6.1), rendered as a hire renders it,
/// parses as `caster.exam/1` and lints clean against the project the hire makes, with the instruments where the
/// owner keeps them: incomplete (no scenes, no threshold), never invalid. Every instrument it runs, and every file
/// of its tool chain, is a path the template's preparation asks the Head to build.
#[test]
fn template_exams_parse_and_lint_clean() {
    let mut section = alpha();
    let mut taste = SpecialistClass::default();
    taste.taste = true;
    taste.paths = vec!["src/alpha/look/**".into()];
    section.classes.insert("taste".into(), taste);
    // An owns glob may end in `/` (read as `/**`): the skeleton copies it into `affected_by`.
    section.owns.push("docs/alpha/".into());
    for kind in SPECIALIST_KINDS {
        let draft = load_hire_draft(draft_of(kind, &section).path(), "alpha").expect("loads");
        let file = draft
            .files
            .iter()
            .find(|f| f.path == "proof/exam.toml")
            .expect("the exam skeleton");
        assert!(draft.from_template.contains(&file.path), "{kind}");
        let exam = caster_formats::exam::parse(&file.content).unwrap_or_else(|e| panic!("{kind}: {e}"));
        assert!(!exam.items.is_empty(), "{kind}");
        assert_eq!(
            exam.classes.keys().collect::<Vec<_>>(),
            ["core", "taste"],
            "{kind}: one exam class per class"
        );

        let mut cfg = base();
        cfg.specialists.insert("alpha".into(), draft.section.clone());
        cfg.proof.instrument_paths = vec!["tools/proof/**".into()];
        let findings = caster_core::proof::lint(&exam, &cfg, "alpha");
        assert!(findings.is_empty(), "{kind}: {findings:?}");

        let needs: Vec<&str> = draft.preparation.need.iter().map(|n| n.path.as_str()).collect();
        for (name, item) in &exam.items {
            assert!(needs.contains(&item.instrument.as_str()), "{kind} {name}: {needs:?}");
            for u in &item.uses {
                assert!(needs.contains(&u.as_str()), "{kind} {name}: {u}");
            }
        }
        for n in &draft.preparation.need {
            assert!(caster_core::proof::runner_of(&n.path).is_some(), "{kind}: {}", n.path);
        }

        // Without the instrument paths in caster.toml, the same skeleton names files no exam may run.
        cfg.proof.instrument_paths.clear();
        let findings = caster_core::proof::lint(&exam, &cfg, "alpha");
        assert!(
            !findings.is_empty() && findings.iter().all(|f| f.id == "EX006"),
            "{kind}: {findings:?}"
        );
    }
}

/// The example a skeleton's header shows (`# [[item]]` or `# [[mutant]]` to the next `#` line), uncommented, with its
/// placeholders filled in.
fn header_example(text: &str, table: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines
        .iter()
        .position(|l| *l == format!("# {table}"))
        .unwrap_or_else(|| panic!("no {table} example in {text}"));
    lines[start..]
        .iter()
        .take_while(|l| **l != "#")
        .map(|l| l.strip_prefix("# ").unwrap_or(l))
        .collect::<Vec<_>>()
        .join("\n")
        .replace("<name>", "edge")
        .replace("<file>", "g1.png")
        .replace("<low>", "1")
        .replace("<high>", "3")
}

/// The rubric skeleton each template commits, and the visual kind's mutant specs (docs/design/specialists.md §7.6),
/// hold no entry and read as the merge reads them, strictly; the example their header shows reads so too, and the
/// rubric's lints clean, so a slice that copies the format writes what the merge takes.
#[test]
fn template_rubric_and_mutants_skeletons_show_a_format_the_merge_reads() {
    for kind in SPECIALIST_KINDS {
        let draft = load_hire_draft(draft_of(kind, &alpha()).path(), "alpha").expect("loads");
        let file = |path: &str| draft.files.iter().find(|f| f.path == path).map(|f| f.content.clone());
        let rubric = file("proof/rubric.toml").expect("the rubric skeleton");
        assert!(draft.from_template.contains(&"proof/rubric.toml".to_string()), "{kind}");
        let parsed = caster_formats::rubric::parse(&rubric).unwrap_or_else(|e| panic!("{kind}: {e}"));
        assert!(parsed.item.is_empty(), "{kind}");
        assert_eq!(caster_formats::rubric::goldens(&rubric).unwrap(), Vec::<String>::new());
        let example = header_example(&rubric, "[[item]]");
        let one = caster_formats::rubric::parse(&example).unwrap_or_else(|e| panic!("{kind}: {e}\n{example}"));
        assert_eq!(one.item.len(), 1, "{kind}: {example}");
        assert_eq!(one.item[0].id, "alpha.edge");
        let findings = caster_formats::rubric::lint(&one, "alpha");
        assert!(findings.is_empty(), "{kind}: {findings:?}");

        let mutants = file("proof/mutants.toml");
        assert_eq!(mutants.is_some(), *kind == "visual", "{kind}");
        if let Some(text) = mutants {
            let parsed = caster_formats::exam::parse_mutants(&text).unwrap_or_else(|e| panic!("{kind}: {e}"));
            assert!(parsed.mutant.is_empty(), "{kind}");
            let example = header_example(&text, "[[mutant]]");
            let one =
                caster_formats::exam::parse_mutants(&example).unwrap_or_else(|e| panic!("{kind}: {e}\n{example}"));
            assert_eq!(one.mutant.len(), 1, "{kind}: {example}");
            assert_eq!(
                (one.mutant[0].item.as_str(), one.mutant[0].golden.as_str()),
                ("alpha.golden", "golden/g1.png")
            );
        }
    }
}
