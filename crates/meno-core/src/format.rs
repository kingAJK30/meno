//! The deck file format: parse, serialise, and CSV/TSV import.
//!
//! ```text
//! # Deck: Biology 101
//! Tags: cells, midterm
//!
//! Q: What organelle produces ATP?
//! A: Mitochondria
//! Alt: mitochondrion
//! Why: Oxidative phosphorylation happens in the inner membrane.
//! Tags: organelles
//!
//! C: Water is {{polar}} because of its bent shape.
//!
//! Q: Which is a prokaryote?
//! - [ ] Yeast
//! - [x] E. coli
//! ```
//!
//! A new `Q:` or `C:` line starts an item. Lines that match no field keyword
//! continue the previous field, so answers and prompts can span lines.

use crate::model::{Choice, DeckDraft, ItemDraft, Kind};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum FormatError {
    #[error("line {line}: {msg}")]
    Parse { line: usize, msg: String },
    #[error("csv: {0}")]
    Csv(String),
}

fn err<T>(line: usize, msg: &str) -> Result<T, FormatError> {
    Err(FormatError::Parse {
        line,
        msg: msg.to_string(),
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Field {
    None,
    Prompt,
    Answer,
    Alt,
    Why,
}

#[derive(Default)]
struct Pending {
    line: usize,
    cloze: bool,
    prompt: String,
    answer: String,
    alts: Vec<String>,
    why: String,
    tags: Vec<String>,
    options: Vec<Choice>,
}

fn split_tags(s: &str) -> Vec<String> {
    s.split(',')
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect()
}

fn append(buf: &mut String, text: &str) {
    if !buf.is_empty() {
        buf.push('\n');
    }
    buf.push_str(text);
}

fn finish(p: Pending) -> Result<ItemDraft, FormatError> {
    let prompt = p.prompt.trim().to_string();
    if prompt.is_empty() {
        return err(p.line, "empty question");
    }
    let explanation = Some(p.why.trim().to_string()).filter(|w| !w.is_empty());
    let kind = if p.cloze {
        if !prompt.contains("{{") || !prompt.contains("}}") {
            return err(p.line, "cloze item has no {{blank}}");
        }
        Kind::Cloze
    } else if !p.options.is_empty() {
        if !p.options.iter().any(|o| o.correct) {
            return err(p.line, "multiple-choice item has no [x] option");
        }
        Kind::Choice { options: p.options }
    } else if !p.answer.trim().is_empty() {
        let mut answers = vec![p.answer.trim().to_string()];
        answers.extend(
            p.alts
                .into_iter()
                .map(|a| a.trim().to_string())
                .filter(|a| !a.is_empty()),
        );
        Kind::Short { answers }
    } else {
        // No answer and no options: a multiple-choice item awaiting
        // generated distractors is only valid with an answer.
        return err(p.line, "question has no answer");
    };
    Ok(ItemDraft {
        prompt,
        kind,
        explanation,
        tags: p.tags,
    })
}

/// Parse a deck file.
pub fn parse_deck(input: &str) -> Result<DeckDraft, FormatError> {
    let mut deck = DeckDraft::default();
    let mut cur: Option<Pending> = None;
    let mut field = Field::None;

    for (i, raw) in input.lines().enumerate() {
        let n = i + 1;
        let line = raw.trim_end();
        let t = line.trim_start();

        if cur.is_none() {
            if let Some(rest) = t.strip_prefix("# Deck:") {
                deck.name = rest.trim().to_string();
                continue;
            }
            if let Some(rest) = strip_ci(t, "tags:") {
                deck.tags = split_tags(rest);
                continue;
            }
        }

        let starts_item = strip_ci(t, "q:")
            .map(|r| (false, r))
            .or_else(|| strip_ci(t, "c:").map(|r| (true, r)));
        if let Some((cloze, rest)) = starts_item {
            if let Some(p) = cur.take() {
                deck.items.push(finish(p)?);
            }
            cur = Some(Pending {
                line: n,
                cloze,
                prompt: rest.trim().to_string(),
                ..Default::default()
            });
            field = Field::Prompt;
            continue;
        }

        let Some(p) = cur.as_mut() else {
            if t.is_empty() {
                continue;
            }
            return err(n, "text before the first Q: or C:");
        };

        if let Some(rest) = strip_ci(t, "a:") {
            p.answer = rest.trim().to_string();
            field = Field::Answer;
        } else if let Some(rest) = strip_ci(t, "alt:") {
            p.alts.push(rest.trim().to_string());
            field = Field::Alt;
        } else if let Some(rest) = strip_ci(t, "why:") {
            p.why = rest.trim().to_string();
            field = Field::Why;
        } else if let Some(rest) = strip_ci(t, "tags:") {
            p.tags = split_tags(rest);
            field = Field::None;
        } else if let Some((correct, text)) = parse_option(t) {
            p.options.push(Choice { text, correct });
            field = Field::None;
        } else if t.is_empty() {
            // Blank lines are kept inside multi-line fields only if followed by more text.
            continue;
        } else {
            match field {
                Field::Prompt => append(&mut p.prompt, t),
                Field::Answer => append(&mut p.answer, t),
                Field::Alt => {
                    if let Some(last) = p.alts.last_mut() {
                        append(last, t)
                    }
                }
                Field::Why => append(&mut p.why, t),
                Field::None => return err(n, "unrecognised line"),
            }
        }
    }
    if let Some(p) = cur.take() {
        deck.items.push(finish(p)?);
    }
    Ok(deck)
}

fn strip_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() >= prefix.len()
        && s.is_char_boundary(prefix.len())
        && s[..prefix.len()].eq_ignore_ascii_case(prefix)
    {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

fn parse_option(t: &str) -> Option<(bool, String)> {
    let rest = t.strip_prefix('-')?.trim_start();
    if let Some(r) = rest
        .strip_prefix("[x]")
        .or_else(|| rest.strip_prefix("[X]"))
    {
        Some((true, r.trim().to_string()))
    } else {
        rest.strip_prefix("[ ]")
            .map(|r| (false, r.trim().to_string()))
    }
}

/// Serialise a deck back to the deck file format. `parse_deck(&write_deck(d)) == d`.
/// One item in the deck-file format, without a deck header, as it is edited.
pub fn write_item(item: &crate::model::ItemDraft) -> String {
    let deck = DeckDraft {
        name: "x".into(),
        tags: vec![],
        items: vec![item.clone()],
    };
    let text = write_deck(&deck);
    match text.split_once("\n\n") {
        Some((_, body)) => body.trim_end().to_string(),
        None => text,
    }
}

pub fn write_deck(deck: &DeckDraft) -> String {
    let mut out = String::new();
    out.push_str(&format!("# Deck: {}\n", deck.name));
    if !deck.tags.is_empty() {
        out.push_str(&format!("Tags: {}\n", deck.tags.join(", ")));
    }
    for item in &deck.items {
        out.push('\n');
        let key = if matches!(item.kind, Kind::Cloze) {
            "C"
        } else {
            "Q"
        };
        out.push_str(&format!("{key}: {}\n", item.prompt));
        match &item.kind {
            Kind::Short { answers } => {
                out.push_str(&format!("A: {}\n", answers[0]));
                for alt in &answers[1..] {
                    out.push_str(&format!("Alt: {alt}\n"));
                }
            }
            Kind::Cloze => {}
            Kind::Choice { options } => {
                for o in options {
                    out.push_str(&format!(
                        "- [{}] {}\n",
                        if o.correct { "x" } else { " " },
                        o.text
                    ));
                }
            }
        }
        if let Some(w) = &item.explanation {
            out.push_str(&format!("Why: {w}\n"));
        }
        if !item.tags.is_empty() {
            out.push_str(&format!("Tags: {}\n", item.tags.join(", ")));
        }
    }
    out
}

/// Import `question,answer` rows (CSV, or TSV when `delimiter` is `b'\t'`).
/// An optional third column holds comma-free tags separated by `;`.
/// A header row `question,answer` is skipped.
pub fn import_csv(input: &str, name: &str, delimiter: u8) -> Result<DeckDraft, FormatError> {
    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(false)
        .flexible(true)
        .from_reader(input.as_bytes());
    let mut deck = DeckDraft {
        name: name.to_string(),
        ..Default::default()
    };
    for (i, rec) in rdr.records().enumerate() {
        let rec = rec.map_err(|e| FormatError::Csv(e.to_string()))?;
        let q = rec.get(0).unwrap_or("").trim();
        let a = rec.get(1).unwrap_or("").trim();
        if i == 0 && q.eq_ignore_ascii_case("question") && a.eq_ignore_ascii_case("answer") {
            continue;
        }
        if q.is_empty() && a.is_empty() {
            continue;
        }
        if q.is_empty() || a.is_empty() {
            return err(i + 1, "row needs both a question and an answer");
        }
        let tags = rec
            .get(2)
            .map(|t| {
                t.split(';')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        deck.items.push(ItemDraft {
            prompt: q.to_string(),
            kind: Kind::Short {
                answers: vec![a.to_string()],
            },
            explanation: None,
            tags,
        });
    }
    Ok(deck)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "# Deck: Biology 101
Tags: cells, midterm

Q: What organelle produces ATP?
A: Mitochondria
Alt: mitochondrion
Why: Oxidative phosphorylation happens in the inner membrane.
Tags: organelles

C: Water is {{polar}} because of its {{bent}} shape.

Q: Which is a prokaryote?
- [ ] Yeast
- [x] E. coli
";

    #[test]
    fn parses_all_three_kinds() {
        let d = parse_deck(SAMPLE).unwrap();
        assert_eq!(d.name, "Biology 101");
        assert_eq!(d.tags, vec!["cells", "midterm"]);
        assert_eq!(d.items.len(), 3);
        assert_eq!(
            d.items[0].kind,
            Kind::Short {
                answers: vec!["Mitochondria".into(), "mitochondrion".into()]
            }
        );
        assert_eq!(
            d.items[0].explanation.as_deref(),
            Some("Oxidative phosphorylation happens in the inner membrane.")
        );
        assert_eq!(d.items[0].tags, vec!["organelles"]);
        assert_eq!(d.items[1].cloze_blanks(), vec!["polar", "bent"]);
        match &d.items[2].kind {
            Kind::Choice { options } => {
                assert_eq!(options.len(), 2);
                assert!(options[1].correct);
            }
            k => panic!("{k:?}"),
        }
    }

    #[test]
    fn round_trips() {
        let d = parse_deck(SAMPLE).unwrap();
        assert_eq!(parse_deck(&write_deck(&d)).unwrap(), d);
    }

    #[test]
    fn multiline_fields_and_commas() {
        let d =
            parse_deck("Q: List the primary colours,\nin order\nA: red, yellow,\nblue\n").unwrap();
        assert_eq!(d.items[0].prompt, "List the primary colours,\nin order");
        assert_eq!(
            d.items[0].kind,
            Kind::Short {
                answers: vec!["red, yellow,\nblue".into()]
            }
        );
    }

    #[test]
    fn keywords_are_case_insensitive() {
        assert_eq!(parse_deck("q: x\na: y\n").unwrap().items.len(), 1);
    }

    #[test]
    fn reports_errors_with_line_numbers() {
        assert_eq!(
            parse_deck("Q: x\n").unwrap_err(),
            FormatError::Parse {
                line: 1,
                msg: "question has no answer".into()
            }
        );
        assert!(matches!(
            parse_deck("C: no blank here\n").unwrap_err(),
            FormatError::Parse { line: 1, .. }
        ));
        assert!(matches!(
            parse_deck("Q: x\n- [ ] a\n- [ ] b\n").unwrap_err(),
            FormatError::Parse { line: 1, .. }
        ));
        assert!(matches!(
            parse_deck("stray text\nQ: x\nA: y\n").unwrap_err(),
            FormatError::Parse { line: 1, .. }
        ));
    }

    #[test]
    fn csv_import_handles_quotes_header_and_tags() {
        let d = import_csv(
            "question,answer,tags\n\"Capital, of France?\",Paris,geo;eu\nSky colour?,blue\n",
            "Geo",
            b',',
        )
        .unwrap();
        assert_eq!(d.items.len(), 2);
        assert_eq!(d.items[0].prompt, "Capital, of France?");
        assert_eq!(d.items[0].tags, vec!["geo", "eu"]);
    }

    #[test]
    fn tsv_import() {
        let d = import_csv("2+2\t4\n", "Math", b'\t').unwrap();
        assert_eq!(
            d.items[0].kind,
            Kind::Short {
                answers: vec!["4".into()]
            }
        );
    }

    #[test]
    fn csv_row_missing_answer_is_an_error() {
        assert!(import_csv("only question,\n", "x", b',').is_err());
    }
}
