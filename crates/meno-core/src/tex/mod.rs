//! TeX math for a terminal.
//!
//! A terminal cannot typeset, so math is approximated in Unicode: `\frac{1}{2}`
//! becomes ½, `x^2` becomes x², `\sqrt{x}` becomes √x, and Greek letters,
//! operators and arrows become their symbols. What has no Unicode form falls
//! back to a readable one (`x^(n+1)`). The TeX source is always what is
//! stored; only display (and grading) go through this module.
//!
//! Math is recognised between `$…$`, `$$…$$`, `\(…\)` and `\[…\]`. A dollar
//! sign is only an opener when followed by a non-space and only a closer when
//! preceded by a non-space and not followed by a digit, so prose such as
//! "between $5 and $10" is left alone. `\$` is a literal dollar.
//!
//! How it works: [`spans`] finds the math in a text, `parse` turns TeX into a
//! small tree, and `print` writes the tree out in a `Style`: `Unicode` for
//! people, `Plain` for comparing typed answers.

mod parse;
mod plain;
mod print;
mod spans;
mod tables;
mod unicode;

pub use spans::{spans, Span};

use plain::Plain;
use print::{render_math, Style};
use tables::{GREEK, SUB, SUP, SYMBOLS};
use unicode::Unicode;

fn render_with<S: Style>(text: &str, style: &S, bare: bool) -> String {
    if !text.contains('$') && !text.contains('\\') && !(bare && has_bare_script(text)) {
        return text.to_string();
    }
    spans(text)
        .into_iter()
        .map(|s| match s {
            Span::Text(t) if bare => bare_scripts(&t, style),
            Span::Text(t) => t,
            Span::Math { src, display } => {
                let m = render_math(&src, style);
                if display && style.pad_display_math() {
                    format!(" {m} ")
                } else {
                    m
                }
            }
        })
        .collect()
}

/// Where a script argument written without dollar signs ends, if it is one:
/// `{...}`, digits (with an optional sign for `^`), or a single letter.
fn bare_arg(chars: &[char], i: usize, sup: bool) -> Option<usize> {
    let mut j = i + 1;
    if chars.get(j) == Some(&'{') {
        let close = chars[j..].iter().position(|&c| c == '}')?;
        return (close > 1 && close < 12).then_some(j + close + 1);
    }
    if sup && matches!(chars.get(j), Some('-' | '+' | '−')) {
        j += 1;
    }
    let start = j;
    while chars.get(j).is_some_and(|c| c.is_ascii_digit()) {
        j += 1;
    }
    if j > start {
        return Some(j);
    }
    // One letter, but not the start of a longer word (so `snake_case` is left alone).
    let c = *chars.get(start)?;
    (sup && c.is_ascii_alphabetic() && !chars.get(start + 1).is_some_and(|n| n.is_alphanumeric()))
        .then_some(start + 1)
}

pub fn has_bare_script(text: &str) -> bool {
    text.contains('^') || text.contains('_')
}

/// Split out `x^2`, `10^{-3}` and `H_2O` written without dollar signs: each
/// script becomes a math span holding just `^2` or `_2`.
pub fn split_bare(text: &str) -> Vec<Span> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let base_ok =
            i > 0 && (chars[i - 1].is_alphanumeric() || matches!(chars[i - 1], ')' | ']' | '}'));
        if (c == '^' || c == '_') && base_ok {
            if let Some(end) = bare_arg(&chars, i, c == '^') {
                if !buf.is_empty() {
                    out.push(Span::Text(std::mem::take(&mut buf)));
                }
                out.push(Span::Math {
                    src: chars[i..end].iter().collect(),
                    display: false,
                });
                i = end;
                continue;
            }
        }
        buf.push(c);
        i += 1;
    }
    if !buf.is_empty() {
        out.push(Span::Text(buf));
    }
    out
}

fn bare_scripts<S: Style>(text: &str, style: &S) -> String {
    if !has_bare_script(text) {
        return text.to_string();
    }
    split_bare(text)
        .into_iter()
        .map(|s| match s {
            Span::Text(t) => t,
            Span::Math { src, .. } => render_math(&src, style),
        })
        .collect()
}

/// Render for display: math becomes Unicode.
pub fn render(text: &str) -> String {
    render_with(text, &Unicode, true)
}

/// Render for comparing answers: math becomes plain text.
pub fn render_plain(text: &str) -> String {
    render_with(text, &Plain, false)
}

/// Convert `$…$` to Anki's `\(…\)` and `$$…$$` to `\[…\]`, which Anki renders itself.
pub fn to_anki_math(text: &str) -> String {
    if !text.contains('$') && !text.contains('\\') {
        return text.to_string();
    }
    spans(text)
        .into_iter()
        .map(|s| match s {
            Span::Text(t) => t,
            Span::Math {
                src,
                display: false,
            } => format!("\\({src}\\)"),
            Span::Math { src, display: true } => format!("\\[{src}\\]"),
        })
        .collect()
}

/// A plain ASCII stand-in for a Unicode math character that people type
/// differently (superscripts, Greek letters, √), so `x²` and `x^2` compare equal.
pub fn fold_for_grading(c: char) -> Option<String> {
    if let Some(p) = SUP
        .iter()
        .chain(SUB.iter())
        .find(|(_, u)| *u == c)
        .map(|(p, _)| *p)
    {
        return Some(p.to_string());
    }
    if let Some((name, _, _)) = SYMBOLS
        .iter()
        .find(|(_, u, _)| u.chars().eq([c]))
        .filter(|(n, _, _)| GREEK.contains(n))
    {
        // A trailing space keeps "πr" two words, like "pi r".
        return Some(format!("{name} "));
    }
    match c {
        '√' => Some("sqrt ".into()),
        '∞' => Some("inf".into()),
        '−' => Some("-".into()),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
