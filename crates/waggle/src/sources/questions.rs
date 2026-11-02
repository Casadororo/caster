//! The owner's questions file. A numbered heading at any level (`## 21. ...`, `### 7. ...`) starts a question; other
//! headings (`## A. Bloqueiam o marco 1`) are groups. Each question has one or more "Resposta:" lines (plain or
//! `**Resposta:**`); one with nothing after it is open. Open questions sort first, newest number first.

use crate::model::Question;

pub fn parse(text: &str) -> Vec<Question> {
    let mut out: Vec<Question> = Vec::new();
    let mut in_question = false;
    for line in text.lines() {
        if let Some(h) = heading(line) {
            match h.split_once(". ") {
                Some((n, t)) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => {
                    out.push(Question {
                        number: n.to_string(),
                        title: t.to_string(),
                        open: 0,
                        total: 0,
                        body: String::new(),
                    });
                    in_question = true;
                }
                _ => in_question = false,
            }
            continue;
        }
        if !in_question {
            continue;
        }
        let Some(q) = out.last_mut() else { continue };
        q.body.push_str(line);
        q.body.push('\n');
        let mut rest = line;
        while let Some(i) = rest.find("Resposta:") {
            q.total += 1;
            let after = &rest[i + "Resposta:".len()..];
            let answer = after
                .split("Resposta:")
                .next()
                .unwrap_or("")
                .trim_matches(|c: char| c.is_whitespace() || "*_`".contains(c));
            if answer.is_empty() {
                q.open += 1;
            }
            rest = after;
        }
    }
    out.retain(|q| q.total > 0);
    let num = |q: &Question| q.number.parse::<u32>().unwrap_or(0);
    out.sort_by(|a, b| (b.open > 0).cmp(&(a.open > 0)).then(num(b).cmp(&num(a))));
    out
}

/// The text of a markdown heading of level 2 to 4.
fn heading(line: &str) -> Option<&str> {
    let hashes = line.chars().take_while(|c| *c == '#').count();
    if !(2..=4).contains(&hashes) {
        return None;
    }
    line[hashes..].strip_prefix(' ')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_and_answered() {
        let text = "# Perguntas\nResponda na linha `**Resposta:**`.\n\n## A. Bloqueiam\n\n### 1. Corpos\n**Resposta:** Sim\n\n### 7. Teste\n**Resposta:** \n\n## 21. Golpe na cara\n\n1. Opção\n\nResposta:\n\n## 20. Stoker\nResposta: só a janela\n\n## 22. Planta\n0. OK?  Resposta:\n1. Descida?  Resposta: sim\n";
        let q = parse(text);
        let get = |n: &str| q.iter().find(|x| x.number == n).unwrap();
        assert_eq!(q.len(), 5, "the group A is not a question");
        assert_eq!((get("1").open, get("1").total), (0, 1));
        assert_eq!(
            (get("7").open, get("7").total),
            (1, 1),
            "**Resposta:** with nothing after is open"
        );
        assert_eq!((get("21").open, get("21").total), (1, 1));
        assert_eq!((get("20").open, get("20").total), (0, 1));
        assert_eq!((get("22").open, get("22").total), (1, 2));
        assert_eq!(get("22").title, "Planta");
        let order: Vec<&str> = q.iter().map(|x| x.number.as_str()).collect();
        assert_eq!(order, ["22", "21", "7", "20", "1"], "open first, newest first");
    }
}
