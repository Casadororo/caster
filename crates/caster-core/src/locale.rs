//! Locale presets: `en`, `pt-BR` and `legacy` (architecture §6.6, §10.4). The type lives in caster-contracts.
//!
//! A locale names the question markers of `questions.md` and the owner's words: the go and hold words, the
//! sign-off words, the mark of a recommended option, the words of a request in a prompt (the cancel words and the
//! team words the Head answers to), the accept words of a rebaseline, and the words of the `machine` act
//! (specialists §8). `[owner] go_words` and `hold_words` add to the locale's words when an owner act is matched
//! ([`crate::owner::match_owner_act`]).

use caster_contracts::config::ProjectConfig;
pub use caster_contracts::locale::Locale;

/// The tags [`preset`] knows, besides `custom` (which [`resolve`] builds from `[questions]`).
pub const TAGS: &[&str] = &["en", "pt-BR", "legacy"];

fn words(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

fn en() -> Locale {
    let mut l = Locale::default();
    l.tag = "en".into();
    l.answer = "Answer".into();
    l.default = "Default".into();
    l.question = "Question".into();
    l.context = "Context".into();
    l.options = "Options".into();
    l.blocks = "Blocks".into();
    l.source = "Source".into();
    l.go = words(&["go"]);
    l.hold = words(&["hold", "pause"]);
    l.signoff = words(&["signoff", "sign-off", "sign off"]);
    l.recommend = words(&["recommended"]);
    l.cancel = words(&["cancel"]);
    l.team = words(&["team"]);
    l.accept = words(&["accept"]);
    l.machine = words(&["machine"]);
    l
}

fn pt_br() -> Locale {
    let mut l = Locale::default();
    l.tag = "pt-BR".into();
    l.answer = "Resposta".into();
    l.default = "Padrão".into();
    l.question = "Pergunta".into();
    l.context = "Contexto".into();
    l.options = "Opções".into();
    l.blocks = "Bloqueia".into();
    l.source = "Fonte".into();
    // The English command words stay valid: owners type them in either language.
    l.go = words(&["go", "continua", "continue", "segue", "pode seguir"]);
    l.hold = words(&["hold", "pause", "pausa", "para"]);
    l.signoff = words(&["signoff", "sign-off", "aprovo"]);
    l.recommend = words(&["recomendo", "recomendado"]);
    l.cancel = words(&["cancela", "cancel"]);
    l.team = words(&["equipe", "pessoal", "team"]);
    l.accept = words(&["aceito", "accept"]);
    l.machine = words(&["libera a máquina", "libera a maquina", "machine"]);
    l
}

/// The legacy dashboard layout (`## 21. Title`, `(padrão: …)`): the pt-BR words with a lower-case default mark.
fn legacy() -> Locale {
    let mut l = pt_br();
    l.tag = "legacy".into();
    l.default = "padrão".into();
    l
}

/// A preset by tag (`en`, `pt-BR`, `legacy`; the tag ignores case and accepts `pt`, `pt_BR`); an unknown tag
/// gives `en`.
pub fn preset(tag: &str) -> Locale {
    match tag.trim().to_ascii_lowercase().replace('_', "-").as_str() {
        "pt-br" | "pt" => pt_br(),
        "legacy" => legacy(),
        _ => en(),
    }
}

/// Whether `tag` names a preset or `custom`.
pub fn is_known(tag: &str) -> bool {
    let t = tag.trim().to_ascii_lowercase().replace('_', "-");
    matches!(t.as_str(), "en" | "pt-br" | "pt" | "legacy" | "custom")
}

/// The project's locale: its `owner_language` preset, with `[questions]` overrides for `custom` (unset keys keep
/// the `en` marker).
pub fn resolve(p: &ProjectConfig) -> Locale {
    let lang = p.project.owner_language.trim();
    if !lang.eq_ignore_ascii_case("custom") {
        return preset(lang);
    }
    let mut l = en();
    l.tag = "custom".into();
    if let Some(q) = &p.questions {
        let set = |slot: &mut String, v: &Option<String>| {
            if let Some(v) = v.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
                *slot = v.to_string();
            }
        };
        set(&mut l.question, &q.question);
        set(&mut l.context, &q.context);
        set(&mut l.options, &q.options);
        set(&mut l.default, &q.default);
        set(&mut l.blocks, &q.blocks);
        set(&mut l.source, &q.source);
        set(&mut l.answer, &q.answer);
    }
    l
}

/// The acts the owner types that a name must not be, beyond the locales' go, hold, sign-off, cancel, team, accept
/// and machine words: the new acts of the specialists design (§1.2, §6, §9.1) in English and pt-BR that no prompt
/// form reads yet. A word that joins a preset leaves this list.
const ACT_WORDS: &[&str] = &[
    "allow",
    "certify",
    "escape",
    "escaped",
    "teach",
    "audit",
    "charter",
    "hire",
    "efetivar",
    "efetivado",
    "ensina",
    "escapou",
    "abrir frente",
];

/// Lower case, single spaces, without a final `.` or `!`: the form names and act words are compared in.
pub fn norm_word(s: &str) -> String {
    let s = s.trim().trim_end_matches(['.', '!']).trim();
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Every word a specialist's display name may not equal (CFG034), normalised by [`norm_word`]: the go, hold,
/// sign-off, cancel, team, accept and machine words of every preset (a name is read in any of the owner's languages),
/// the project's own `[owner] go_words` and `hold_words`, and [`ACT_WORDS`].
pub fn act_words(p: &ProjectConfig) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tag in TAGS {
        let l = preset(tag);
        let all =
            l.go.iter()
                .chain(&l.hold)
                .chain(&l.signoff)
                .chain(&l.cancel)
                .chain(&l.team)
                .chain(&l.accept)
                .chain(&l.machine);
        out.extend(all.map(|w| norm_word(w)));
    }
    out.extend(p.owner.go_words.iter().chain(&p.owner.hold_words).map(|w| norm_word(w)));
    out.extend(ACT_WORDS.iter().map(|w| (*w).to_string()));
    out.retain(|w| !w.is_empty());
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_contracts::config::QuestionsSection;

    #[test]
    fn presets_by_tag() {
        assert_eq!(preset("en").answer, "Answer");
        assert_eq!(preset("pt-BR").answer, "Resposta");
        assert_eq!(preset("pt_br").options, "Opções");
        assert_eq!(preset("legacy").default, "padrão");
        assert_eq!(preset("legacy").tag, "legacy");
        assert_eq!(preset("klingon").tag, "en", "an unknown tag gives en");
        assert!(preset("en").hold.contains(&"pause".to_string()));
        for tag in TAGS {
            let l = preset(tag);
            assert_eq!(&l.tag, tag);
            for w in [
                &l.answer,
                &l.default,
                &l.question,
                &l.context,
                &l.options,
                &l.blocks,
                &l.source,
            ] {
                assert!(!w.is_empty(), "{tag}");
            }
            assert!(!l.go.is_empty() && !l.hold.is_empty() && !l.signoff.is_empty() && !l.recommend.is_empty());
            assert!(
                !l.cancel.is_empty() && !l.team.is_empty() && !l.accept.is_empty() && !l.machine.is_empty(),
                "{tag}"
            );
            assert!(is_known(tag));
        }
        assert!(is_known("custom") && !is_known("fr"));
    }

    #[test]
    fn custom_questions_override_en() {
        let mut p = ProjectConfig::default();
        p.project.owner_language = "custom".into();
        let mut q = QuestionsSection::default();
        q.answer = Some("Antwort".into());
        q.question = Some("  ".into());
        p.questions = Some(q);
        let l = resolve(&p);
        assert_eq!(l.tag, "custom");
        assert_eq!(l.answer, "Antwort");
        assert_eq!(l.question, "Question", "a blank override keeps the en marker");
        p.project.owner_language = "pt-BR".into();
        assert_eq!(resolve(&p).answer, "Resposta", "[questions] applies to custom only");
    }
}
