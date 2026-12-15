//! Cutting a note's text into the chunks generation writes from.

use super::CHUNK_TARGET;

// ---------------------------------------------------------------- chunking

/// Normalise extracted text: trim each line, collapse runs of blank lines to
/// one, and strip the line-ending and control noise extractors leave behind.
pub(crate) fn tidy(text: &str) -> String {
    let mut out = String::new();
    let mut blank = true;
    for line in text.replace('\r', "").split('\n') {
        let line: String = line
            .chars()
            .filter(|c| !c.is_control() || *c == '\t')
            .collect();
        let line = line.trim();
        if line.is_empty() {
            if !blank {
                out.push('\n');
            }
            blank = true;
        } else {
            out.push_str(line);
            out.push('\n');
            blank = false;
        }
    }
    out.trim().to_string()
}

/// Split text into chunks of about `CHUNK_TARGET` characters, breaking between
/// paragraphs where it can and inside one only when a paragraph is too long.
pub fn chunk(text: &str) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut current = String::new();
    let flush = |current: &mut String, chunks: &mut Vec<String>| {
        let t = current.trim();
        if !t.is_empty() {
            chunks.push(t.to_string());
        }
        current.clear();
    };
    for para in text.split("\n\n") {
        for piece in split_long(para.trim(), CHUNK_TARGET * 2) {
            if !current.is_empty() && current.chars().count() + piece.chars().count() > CHUNK_TARGET
            {
                flush(&mut current, &mut chunks);
            }
            if !current.is_empty() {
                current.push_str("\n\n");
            }
            current.push_str(&piece);
        }
    }
    flush(&mut current, &mut chunks);
    chunks
}

/// Cut a too-long paragraph at sentence ends (or at whitespace, or anywhere).
fn split_long(para: &str, max: usize) -> Vec<String> {
    if para.chars().count() <= max {
        return vec![para.to_string()];
    }
    let mut out = Vec::new();
    let mut rest = para;
    while rest.chars().count() > max {
        let limit = rest.char_indices().nth(max).map_or(rest.len(), |(i, _)| i);
        let head = &rest[..limit];
        let cut = head
            .rfind(['.', '!', '?'])
            .map(|i| i + 1)
            .filter(|&i| i > limit / 2)
            .or_else(|| head.rfind(char::is_whitespace).filter(|&i| i > limit / 2))
            .unwrap_or(limit);
        out.push(rest[..cut].trim().to_string());
        rest = rest[cut..].trim_start();
    }
    if !rest.is_empty() {
        out.push(rest.to_string());
    }
    out
}
