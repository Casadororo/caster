//! One question of the owner's file, read for the card: its context, its numbered options with their defaults
//! ("(padrão: sim)") and recommendations ("(recomendo)"), and the lines after them. A question with no numbered
//! options but a closing "A (padrão), ou B?" sentence gets those two as options.

use regex::Regex;
use std::sync::LazyLock;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct QItem {
    /// The option's number as written ("0", "1" ...).
    pub k: String,
    /// The option without its answer, default or recommendation marks.
    pub text: String,
    /// Its first clause (cut at ": ", " (" or "; "), for one-line lists.
    pub short: String,
    /// "(padrão: X)" -> X; a "A (padrão), ou B?" option has "padrão" and `is_default`.
    pub default: Option<String>,
    pub is_default: bool,
    /// "(recomendo)" at its start.
    pub rec: bool,
    /// What follows its "Resposta:" (empty when open).
    pub answer: Option<String>,
}

impl QItem {
    /// What the card shows for its default: "sim", "default" (the option itself is the default), "recommended".
    pub fn default_word(&self) -> Option<String> {
        if let Some(d) = &self.default {
            return Some(if self.is_default { "default".into() } else { d.clone() });
        }
        self.rec.then(|| "recommended".into())
    }

    /// Its "Resposta:" already has text.
    pub fn is_answered(&self) -> bool {
        self.answer.as_deref().is_some_and(|a| !a.trim().is_empty())
    }
}

impl Parsed {
    /// "Question 22: I take the defaults: 1 (Os níveis descem, sim), 2 só arte." for the items still open that have
    /// a default or a recommendation; an item whose Resposta: already has text is left as answered.
    pub fn defaults_reply(&self, n: u32) -> Option<String> {
        let parts: Vec<String> = self
            .items
            .iter()
            .filter(|i| !i.is_answered())
            .filter_map(|i| {
                let w = i.default_word()?;
                Some(if i.is_default || i.rec {
                    format!("{} ({}, {w})", i.k, i.short)
                } else {
                    format!("{} {w}", i.k)
                })
            })
            .collect();
        (!parts.is_empty()).then(|| format!("Question {n}: I take the defaults: {}.", parts.join(", ")))
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Parsed {
    /// Paragraphs before the options (lines reflowed).
    pub context: Vec<String>,
    pub items: Vec<QItem>,
    /// Paragraphs after the options.
    pub tail: Vec<String>,
}

static ITEM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d+)\.\s+(.*)$").unwrap());
static ANSWER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*Resposta:\s*(.*)$").unwrap());
static DEFAULT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\(padrão:\s*([^)]+)\)").unwrap());
static REC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\(recomendo\)\s*").unwrap());
static SHORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r":\s| \(|;\s").unwrap());
static OR_FORM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(.*?)\s*\(padrão\),?\s*ou\s+(.*?)\?\s*Resposta:\s*(.*)$").unwrap());
static TITLE_DATE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(.*?)\s+—\s+(\d\d-\d\d)$").unwrap());
static BARE_ANSWER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\**Resposta:\**\s*$").unwrap());

/// Joins wrapped lines into paragraphs (a blank line ends one).
pub fn reflow(lines: &[&str]) -> Vec<String> {
    let mut paras = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    for ln in lines {
        if ln.trim().is_empty() {
            if !cur.is_empty() {
                paras.push(cur.join(" "));
                cur.clear();
            }
        } else {
            cur.push(ln.trim());
        }
    }
    if !cur.is_empty() {
        paras.push(cur.join(" "));
    }
    paras
}

/// One option's text, its marks taken out.
pub fn clean_item(k: &str, raw: &str) -> QItem {
    let mut item = QItem {
        k: k.to_string(),
        ..QItem::default()
    };
    let mut text = raw.to_string();
    if let Some(m) = ANSWER.captures(&text) {
        item.answer = Some(m[1].trim().to_string());
        let start = m.get(0).map_or(text.len(), |g| g.start());
        text.truncate(start);
    }
    if let Some(m) = DEFAULT.captures(&text) {
        item.default = Some(m[1].trim().to_string());
        let g = m.get(0).unwrap();
        text = format!("{}{}", &text[..g.start()], &text[g.end()..]);
    }
    if let Some(m) = REC.find(&text) {
        item.rec = true;
        text = text[m.end()..].to_string();
    }
    item.text = text.trim().to_string();
    let first = SHORT.split(&item.text).next().unwrap_or("");
    item.short = first.trim_end_matches(['.', '?']).to_string();
    item
}

/// A question's body read into context, options and tail.
pub fn parse(body: &str) -> Parsed {
    let lines: Vec<&str> = body.trim_matches('\n').split('\n').collect();
    let (mut ctx, mut tail): (Vec<&str>, Vec<&str>) = (vec![], vec![]);
    let mut items: Vec<(String, String)> = Vec::new();
    let mut open = false;
    for ln in lines {
        if let Some(m) = ITEM.captures(ln) {
            items.push((m[1].to_string(), m[2].to_string()));
            open = true;
            continue;
        }
        if open && ln.starts_with("   ") && !ln.trim().is_empty() {
            if let Some(last) = items.last_mut() {
                last.1.push(' ');
                last.1.push_str(ln.trim());
            }
            continue;
        }
        if open && ln.trim().is_empty() {
            open = false;
            continue;
        }
        if items.is_empty() {
            ctx.push(ln);
        } else {
            tail.push(ln);
        }
    }
    let mut out: Vec<QItem> = items.iter().map(|(k, raw)| clean_item(k, raw)).collect();
    let mut paras = reflow(&ctx);
    if out.is_empty()
        && let Some(m) = paras.last().and_then(|p| OR_FORM.captures(p))
    {
        let (a, b) = (m[1].trim().to_string(), m[2].trim().to_string());
        out = vec![
            QItem {
                k: "1".into(),
                short: a.clone(),
                text: a,
                default: Some("padrão".into()),
                is_default: true,
                ..QItem::default()
            },
            QItem {
                k: "2".into(),
                short: b.clone(),
                text: b,
                ..QItem::default()
            },
        ];
        paras.pop();
    }
    paras.retain(|p| !BARE_ANSWER.is_match(p.trim()));
    let tail = reflow(&tail)
        .into_iter()
        .filter(|p| !BARE_ANSWER.is_match(p.trim()))
        .collect();
    Parsed {
        context: paras,
        items: out,
        tail,
    }
}

/// "Planta do mapa alpha (W3, Sump) — OK antes do W5 — 10-31" -> (the title, Some("10-31")).
pub fn split_title(title: &str) -> (String, Option<String>) {
    match TITLE_DATE.captures(title) {
        Some(m) => (m[1].to_string(), Some(m[2].to_string())),
        None => (title.to_string(), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const Q22: &str = "\nImagens: C:\\x\\w3_block\\\n(plan.png = planta).\n\n0. A planta está OK?  Resposta:\n1. Os níveis descem 30 -> 0 num só sentido; o conceito tinha a casa\n   acima do pátio. Manter a descida contínua? (padrão: sim)  Resposta:\n2. O esporão é uma parede. Basta, ou uma sacada só\n   de arte no W5? (padrão: só arte)  Resposta:\n3. Uma descida de elevador (G27): opção para o W9. (padrão: não)  Resposta: não\n\n";

    #[test]
    fn defaults_skip_what_is_answered() {
        let p = parse(Q22);
        assert_eq!(
            p.defaults_reply(22).as_deref(),
            Some("Question 22: I take the defaults: 1 sim, 2 só arte."),
            "3 already says não: not sent again"
        );
        let all_answered = parse("1. A? (padrão: sim)  Resposta: não\n");
        assert_eq!(all_answered.defaults_reply(5), None);
    }

    #[test]
    fn options_defaults_and_answers() {
        let p = parse(Q22);
        assert_eq!(p.context, ["Imagens: C:\\x\\w3_block\\ (plan.png = planta)."]);
        assert_eq!(p.items.len(), 4);
        let k: Vec<&str> = p.items.iter().map(|i| i.k.as_str()).collect();
        assert_eq!(k, ["0", "1", "2", "3"]);
        assert_eq!(p.items[0].default, None);
        assert_eq!(
            p.items[0].answer.as_deref(),
            Some(""),
            "open: Resposta with nothing after"
        );
        assert_eq!(p.items[1].default.as_deref(), Some("sim"));
        assert!(
            p.items[1].text.ends_with("Manter a descida contínua?"),
            "{}",
            p.items[1].text
        );
        assert_eq!(p.items[1].short, "Os níveis descem 30 -> 0 num só sentido");
        assert_eq!(p.items[2].default.as_deref(), Some("só arte"));
        assert_eq!(p.items[3].answer.as_deref(), Some("não"));
        assert_eq!(p.items[3].short, "Uma descida de elevador");
        assert_eq!(p.items[1].default_word().as_deref(), Some("sim"));
        assert_eq!(p.items[0].default_word(), None);
    }

    #[test]
    fn recommendation_and_trailing_answer() {
        let body = "Hoje o golpe vale no primeiro capsule.\n\n1. (recomendo) Ponto fraco tem prioridade: se a lâmina passa\n   pelo rosto, vale o ponto fraco.\n2. Só um flag nos ataques que miram o Foreman (menor).\n3. Aceitar: horizontal não acha o rosto.\n\nResposta:\n";
        let p = parse(body);
        assert_eq!(p.items.len(), 3);
        assert!(p.items[0].rec);
        assert_eq!(p.items[0].short, "Ponto fraco tem prioridade");
        assert_eq!(p.items[0].default_word().as_deref(), Some("recommended"));
        assert_eq!(p.items[1].short, "Só um flag nos ataques que miram o Foreman");
        assert!(p.tail.is_empty(), "a bare Resposta: is not a paragraph: {:?}", p.tail);
    }

    #[test]
    fn the_or_form_makes_two_options() {
        let body = "O fit mede os pontos fora.\nVenter 1014, Scalder 1204.\n\nAceitar assim para o alpha (padrão), ou refazer o encaixe depois?  Resposta:\n";
        let p = parse(body);
        assert_eq!(p.context, ["O fit mede os pontos fora. Venter 1014, Scalder 1204."]);
        assert_eq!(p.items.len(), 2);
        assert_eq!(p.items[0].text, "Aceitar assim para o alpha");
        assert!(p.items[0].is_default);
        assert_eq!(p.items[0].default_word().as_deref(), Some("default"));
        assert_eq!(p.items[1].text, "refazer o encaixe depois");
        assert_eq!(p.items[1].default_word(), None);
    }

    #[test]
    fn titles_lose_their_date() {
        assert_eq!(
            split_title("Planta do mapa alpha (W3, Sump) — OK antes do W5 — 10-31"),
            (
                "Planta do mapa alpha (W3, Sump) — OK antes do W5".into(),
                Some("10-31".into())
            )
        );
        assert_eq!(split_title("Munição por carga"), ("Munição por carga".into(), None));
    }
}
