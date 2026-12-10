//! Finding the math in a piece of text: `$…$`, `$$…$$`, `\(…\)` and `\[…\]`.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Span {
    Text(String),
    Math { src: String, display: bool },
}

fn find_seq(chars: &[char], from: usize, seq: &[char]) -> Option<usize> {
    (from..chars.len().saturating_sub(seq.len() - 1)).find(|&j| chars[j..].starts_with(seq))
}

/// Where an inline `$` opened at `i` closes, if it does.
fn inline_close(chars: &[char], i: usize) -> Option<usize> {
    if i + 1 >= chars.len() || chars[i + 1].is_whitespace() {
        return None;
    }
    let mut j = i + 1;
    while j < chars.len() {
        match chars[j] {
            '\\' => j += 1, // skip the escaped character
            '\n' if chars.get(j + 1) == Some(&'\n') => return None,
            '$' => {
                let ok = j > i + 1
                    && !chars[j - 1].is_whitespace()
                    && !chars.get(j + 1).is_some_and(|c| c.is_ascii_digit());
                return ok.then_some(j);
            }
            _ => {}
        }
        j += 1;
    }
    None
}

/// Split text into prose and math spans.
pub fn spans(text: &str) -> Vec<Span> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut i = 0;
    let flush = |buf: &mut String, out: &mut Vec<Span>| {
        if !buf.is_empty() {
            out.push(Span::Text(std::mem::take(buf)));
        }
    };
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() {
            match chars[i + 1] {
                '$' => {
                    buf.push('$');
                    i += 2;
                    continue;
                }
                '(' | '[' => {
                    let (close, display) = if chars[i + 1] == '(' {
                        (['\\', ')'], false)
                    } else {
                        (['\\', ']'], true)
                    };
                    if let Some(j) = find_seq(&chars, i + 2, &close) {
                        flush(&mut buf, &mut out);
                        out.push(Span::Math {
                            src: chars[i + 2..j].iter().collect(),
                            display,
                        });
                        i = j + 2;
                        continue;
                    }
                }
                _ => {}
            }
        }
        if c == '$' {
            if chars.get(i + 1) == Some(&'$') {
                if let Some(j) = find_seq(&chars, i + 2, &['$', '$']) {
                    flush(&mut buf, &mut out);
                    out.push(Span::Math {
                        src: chars[i + 2..j].iter().collect(),
                        display: true,
                    });
                    i = j + 2;
                    continue;
                }
            } else if let Some(j) = inline_close(&chars, i) {
                flush(&mut buf, &mut out);
                out.push(Span::Math {
                    src: chars[i + 1..j].iter().collect(),
                    display: false,
                });
                i = j + 1;
                continue;
            }
        }
        buf.push(c);
        i += 1;
    }
    flush(&mut buf, &mut out);
    out
}
