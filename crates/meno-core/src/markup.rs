//! A small inline markdown for model text: `**bold**`, `*italic*`, `` `code` ``
//! and `-` bullets, with TeX math kept intact inside it.
//!
//! Nothing else is markdown here (no headings, tables or links); a marker with
//! no partner stays as typed. Math is lifted out first, so `**$x^2$**` is bold
//! math and a `*` inside math is never a marker.

use crate::tex::{self, Span};

/// One run of text, or one piece of math, with the formatting around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seg {
    pub piece: Piece,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    Text(String),
    Math { src: String, display: bool },
}

/// Stands in for a math span while the markers are found.
const HOLE: char = '\u{E000}';

fn closer(s: &[char], from: usize, marker: &[char]) -> Option<usize> {
    let mut j = from;
    while j + marker.len() <= s.len() {
        if s[j] == '\n' && s.get(j + 1) == Some(&'\n') {
            return None;
        }
        if s[j..].starts_with(marker) && j > from && !s[j - 1].is_whitespace() {
            // A lone `*` must not be half of a `**`.
            if marker.len() == 1 && (s.get(j + 1) == Some(&marker[0]) || s[j - 1] == marker[0]) {
                j += 1;
                continue;
            }
            return Some(j);
        }
        j += 1;
    }
    None
}

#[derive(Clone, Copy, Default)]
struct Fmt {
    bold: bool,
    italic: bool,
    code: bool,
}

fn inline(s: &[char], fmt: Fmt, out: &mut Vec<(String, Fmt)>) {
    let mut buf = String::new();
    let mut i = 0;
    let flush = |buf: &mut String, out: &mut Vec<(String, Fmt)>| {
        if !buf.is_empty() {
            out.push((std::mem::take(buf), fmt));
        }
    };
    while i < s.len() {
        let opens = |n: usize| s.get(i + n).is_some_and(|c| !c.is_whitespace());
        if s[i] == '`' {
            if let Some(j) = s[i + 1..].iter().position(|&c| c == '`' || c == '\n') {
                if s[i + 1 + j] == '`' && j > 0 {
                    flush(&mut buf, out);
                    let inner: String = s[i + 1..i + 1 + j].iter().collect();
                    out.push((inner, Fmt { code: true, ..fmt }));
                    i += j + 2;
                    continue;
                }
            }
        } else if s[i..].starts_with(&['*', '*']) && opens(2) && s[i + 2] != '*' {
            if let Some(j) = closer(s, i + 2, &['*', '*']) {
                flush(&mut buf, out);
                inline(&s[i + 2..j], Fmt { bold: true, ..fmt }, out);
                i = j + 2;
                continue;
            }
        } else if s[i] == '*' && opens(1) && s[i + 1] != '*' {
            if let Some(j) = closer(s, i + 1, &['*']) {
                flush(&mut buf, out);
                inline(
                    &s[i + 1..j],
                    Fmt {
                        italic: true,
                        ..fmt
                    },
                    out,
                );
                i = j + 1;
                continue;
            }
        }
        buf.push(s[i]);
        i += 1;
    }
    flush(&mut buf, out);
}

/// `- item` and `* item` at the start of a line become `• item`.
fn bullets(text: &str) -> String {
    text.split('\n')
        .map(|l| {
            let t = l.trim_start();
            let indent = &l[..l.len() - t.len()];
            match t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
                Some(rest) if !rest.trim().is_empty() => format!("{indent}• {rest}"),
                _ => l.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Split text into formatted segments.
pub fn parse(text: &str) -> Vec<Seg> {
    let mut maths = Vec::new();
    let mut flat = String::new();
    for sp in tex::spans(text) {
        match sp {
            Span::Text(t) => flat.push_str(&t),
            Span::Math { src, display } => {
                maths.push((src, display));
                flat.push(HOLE);
            }
        }
    }
    let flat = bullets(&flat);
    let chars: Vec<char> = flat.chars().collect();
    let mut runs = Vec::new();
    inline(&chars, Fmt::default(), &mut runs);
    let mut next = 0;
    let mut out = Vec::new();
    for (run, f) in runs {
        let mut buf = String::new();
        let seg = |piece: Piece| Seg {
            piece,
            bold: f.bold,
            italic: f.italic,
            code: f.code,
        };
        for c in run.chars() {
            if c == HOLE && !f.code {
                if !buf.is_empty() {
                    out.push(seg(Piece::Text(std::mem::take(&mut buf))));
                }
                if let Some((src, display)) = maths.get(next).cloned() {
                    out.push(seg(Piece::Math { src, display }));
                }
                next += 1;
            } else {
                buf.push(c);
            }
        }
        if !buf.is_empty() {
            out.push(seg(Piece::Text(buf)));
        }
    }
    out
}

/// The text of one segment, math as Unicode and bare `x^2` / `H_2O` set as scripts.
pub fn display(piece: &Piece) -> String {
    match piece {
        Piece::Text(t) => tex::render(t),
        Piece::Math { src, display } => tex::render(&if *display {
            format!("$${src}$$")
        } else {
            format!("${src}$")
        }),
    }
}

/// The text with the markers removed and math rendered as Unicode.
pub fn plain(text: &str) -> String {
    parse(text).iter().map(|s| display(&s.piece)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flags(text: &str) -> Vec<(String, bool, bool, bool)> {
        parse(text)
            .into_iter()
            .map(|s| {
                let t = match s.piece {
                    Piece::Text(t) => t,
                    Piece::Math { src, .. } => format!("${src}$"),
                };
                (t, s.bold, s.italic, s.code)
            })
            .collect()
    }

    #[test]
    fn bold_italic_and_code() {
        assert_eq!(
            flags("a **b** *c* `d`"),
            vec![
                ("a ".into(), false, false, false),
                ("b".into(), true, false, false),
                (" ".into(), false, false, false),
                ("c".into(), false, true, false),
                (" ".into(), false, false, false),
                ("d".into(), false, false, true),
            ]
        );
    }

    #[test]
    fn unpartnered_markers_stay_as_typed() {
        assert_eq!(plain("2 * 3 * 4 and **oops"), "2 * 3 * 4 and **oops");
        assert_eq!(plain("a ** b"), "a ** b");
    }

    #[test]
    fn math_inside_bold_stays_math() {
        let segs = parse("**$x^2$ grows**");
        assert!(segs.iter().all(|s| s.bold));
        assert!(matches!(&segs[0].piece, Piece::Math { src, .. } if src == "x^2"));
        assert_eq!(plain("**$x^2$ grows**"), "x² grows");
    }

    #[test]
    fn stars_inside_math_are_not_markers() {
        assert_eq!(plain("$a*b$ and $c*d$"), "a*b and c*d");
    }

    #[test]
    fn bullets_become_dots() {
        assert_eq!(plain("Steps:\n- one\n* two"), "Steps:\n• one\n• two");
    }

    #[test]
    fn nested_bold_and_italic() {
        let f = flags("**a *b* c**");
        assert!(f.iter().all(|x| x.1));
        assert!(f.iter().any(|x| x.0 == "b" && x.2));
    }
}
