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
            "research/dossier.md"
        ]
    );
    assert_eq!(draft.files[0].content, "# Charter: written by the draft\n");
    assert_eq!(draft.from_template, ["canon/standards.md", "proof/exam.toml"]);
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
