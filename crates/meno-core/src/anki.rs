//! Anki export as a tab-separated text file using Anki's import headers.
//!
//! Anki's text importer reads `#key:value` header lines, so one file can mix
//! Basic and Cloze notes (`#notetype column:1`). Tags go in column 4.

use crate::model::{DeckDraft, ItemDraft, Kind};

fn html(s: &str) -> String {
    // Anki renders math itself, written as \(...\) and \[...\].
    let s = crate::tex::to_anki_math(s);
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\t', " ")
        .replace("\r\n", "\n")
        .replace('\n', "<br>")
}

/// `{{a}} and {{b}}` becomes `{{c1::a}} and {{c2::b}}`.
fn anki_cloze(prompt: &str) -> String {
    let mut out = String::new();
    let mut rest = prompt;
    let mut n = 0;
    while let Some(start) = rest.find("{{") {
        out.push_str(&html(&rest[..start]));
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            out.push_str(&html(&rest[start..]));
            return out;
        };
        n += 1;
        out.push_str(&format!("{{{{c{n}::{}}}}}", html(&after[..end])));
        rest = &after[end + 2..];
    }
    out.push_str(&html(rest));
    out
}

fn tags(deck: &DeckDraft, item: &ItemDraft) -> String {
    deck.tags
        .iter()
        .chain(&item.tags)
        .map(|t| t.replace(' ', "_"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn why(item: &ItemDraft) -> String {
    item.explanation.as_deref().map(html).unwrap_or_default()
}

/// Render a deck as an Anki-importable text file.
pub fn to_anki_tsv(deck: &DeckDraft) -> String {
    let mut out = String::from("#separator:tab\n#html:true\n#notetype column:1\n#tags column:4\n");
    for item in &deck.items {
        let (notetype, a, b) = match &item.kind {
            Kind::Short { answers } => {
                let mut back = html(&answers[0]);
                for alt in &answers[1..] {
                    back.push_str(&format!("<br>(also: {})", html(alt)));
                }
                if !why(item).is_empty() {
                    back.push_str(&format!("<br><br>{}", why(item)));
                }
                ("Basic", html(&item.prompt), back)
            }
            Kind::Cloze => ("Cloze", anki_cloze(&item.prompt), why(item)),
            Kind::Choice { options } => {
                let list: String = options
                    .iter()
                    .enumerate()
                    .map(|(i, o)| format!("<br>{}. {}", i + 1, html(&o.text)))
                    .collect();
                let right = options
                    .iter()
                    .position(|o| o.correct)
                    .map(|i| format!("{}. {}", i + 1, html(&options[i].text)))
                    .unwrap_or_default();
                let mut back = right;
                if !why(item).is_empty() {
                    back.push_str(&format!("<br><br>{}", why(item)));
                }
                ("Basic", format!("{}<br>{}", html(&item.prompt), list), back)
            }
        };
        out.push_str(&format!("{notetype}\t{a}\t{b}\t{}\n", tags(deck, item)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::parse_deck;

    #[test]
    fn exports_all_kinds_with_anki_headers() {
        let d = parse_deck(
            "# Deck: Bio\nTags: cell bio\n\nQ: What <makes> ATP?\nA: Mitochondria\nAlt: mito\nWhy: Because\nTags: x\n\nC: {{Water}} is {{polar}}.\nWhy: bent\n\nQ: Pick\n- [ ] no\n- [x] yes\n",
        )
        .unwrap();
        let t = to_anki_tsv(&d);
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(
            &lines[..4],
            [
                "#separator:tab",
                "#html:true",
                "#notetype column:1",
                "#tags column:4"
            ]
        );
        assert_eq!(lines[4], "Basic\tWhat &lt;makes&gt; ATP?\tMitochondria<br>(also: mito)<br><br>Because\tcell_bio x");
        assert_eq!(
            lines[5],
            "Cloze\t{{c1::Water}} is {{c2::polar}}.\tbent\tcell_bio"
        );
        assert_eq!(
            lines[6],
            "Basic\tPick<br><br>1. no<br>2. yes\t2. yes\tcell_bio"
        );
    }

    #[test]
    fn every_row_has_exactly_four_fields_even_with_tabs_and_newlines() {
        let d = parse_deck("Q: line one\nline two\twith tab\nA: a\nb\n").unwrap();
        let t = to_anki_tsv(&d);
        for row in t.lines().filter(|l| !l.starts_with('#')) {
            assert_eq!(row.split('\t').count(), 4, "{row}");
        }
        assert!(t.contains("line one<br>line two with tab"));
    }
}

#[cfg(test)]
mod math_tests {
    use super::*;
    use crate::format::parse_deck;

    #[test]
    fn dollar_math_becomes_anki_mathjax_and_everything_else_is_escaped() {
        let d = parse_deck("Q: Area of a circle of radius $r$ & more <b>?\nA: $\\pi r^2$\nWhy: because $$A=\\pi r^2$$\n\nC: The root is $\\sqrt{x}$ and {{pi}}.\n").unwrap();
        let t = to_anki_tsv(&d);
        let rows: Vec<&str> = t.lines().filter(|l| !l.starts_with('#')).collect();
        assert_eq!(rows[0], "Basic\tArea of a circle of radius \\(r\\) &amp; more &lt;b&gt;?\t\\(\\pi r^2\\)<br><br>because \\[A=\\pi r^2\\]\t");
        assert_eq!(
            rows[1],
            "Cloze\tThe root is \\(\\sqrt{x}\\) and {{c1::pi}}.\t\t"
        );
    }
}
