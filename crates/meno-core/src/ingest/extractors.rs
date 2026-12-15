//! Reading the text out of document formats that are archives or markup: docx,
//! epub and html. Pure functions from bytes to text; the byte budget keeps a
//! hostile archive from unpacking into memory.

use std::io::Read;

use super::MAX_FILE_BYTES;

pub(super) fn zip_archive(
    bytes: &[u8],
) -> std::result::Result<zip::ZipArchive<std::io::Cursor<&[u8]>>, String> {
    zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| format!("not a valid file: {e}"))
}

/// How much text may be unpacked from one zip-based file (a Word file, an
/// EPUB) in all. Each entry is also held to this, so a small file that unpacks
/// to gigabytes is refused instead of filling memory.
const MAX_UNPACKED_BYTES: u64 = 200 * 1024 * 1024;

pub(super) fn zip_entry_text(
    zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
    name: &str,
    budget: &mut u64,
) -> std::result::Result<String, String> {
    let mut file = zip.by_name(name).map_err(|e| format!("{name}: {e}"))?;
    let mut buf = Vec::new();
    let allowed = (*budget).min(MAX_FILE_BYTES);
    file.by_ref()
        .take(allowed + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("{name}: {e}"))?;
    if buf.len() as u64 > allowed {
        return Err("the file unpacks to far more text than Meno will read".into());
    }
    *budget -= buf.len() as u64;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

pub(super) fn docx_text(bytes: &[u8]) -> std::result::Result<String, String> {
    let mut zip = zip_archive(bytes)?;
    let mut budget = MAX_UNPACKED_BYTES;
    let xml = zip_entry_text(&mut zip, "word/document.xml", &mut budget)?;
    Ok(docx_xml_to_text(&xml))
}

/// The text of a Word document body: the contents of `<w:t>` runs, with a
/// line break at the end of each paragraph and at each `<w:br/>` or `<w:tab/>`.
pub(super) fn docx_xml_to_text(xml: &str) -> String {
    let mut out = String::new();
    let mut rest = xml;
    while let Some(open) = rest.find('<') {
        let Some(close) = rest[open..].find('>') else {
            break;
        };
        let tag = &rest[open + 1..open + close];
        let after = &rest[open + close + 1..];
        let name = tag.split_whitespace().next().unwrap_or("");
        match name {
            "w:t" if !tag.ends_with('/') => {
                let end = after.find('<').unwrap_or(after.len());
                out.push_str(&decode_entities(&after[..end]));
                rest = &after[end..];
                continue;
            }
            "/w:p" | "w:br/" | "w:br" => out.push('\n'),
            "w:tab/" | "w:tab" => out.push('\t'),
            _ => {}
        }
        rest = after;
    }
    out
}

pub(super) fn epub_text(bytes: &[u8]) -> std::result::Result<String, String> {
    let mut zip = zip_archive(bytes)?;
    let mut pages: Vec<String> = (0..zip.len())
        .filter_map(|i| Some(zip.name_for_index(i)?.ok()?.into_owned()))
        .filter(|n| {
            let n = n.to_ascii_lowercase();
            n.ends_with(".xhtml") || n.ends_with(".html") || n.ends_with(".htm")
        })
        .collect();
    // Reading order is in the package file, but file names are numbered in practice.
    pages.sort();
    let mut out = String::new();
    let mut budget = MAX_UNPACKED_BYTES;
    for name in pages {
        let html = zip_entry_text(&mut zip, &name, &mut budget)?;
        out.push_str(&html_to_text(&html));
        out.push_str("\n\n");
    }
    Ok(out)
}

/// Tags that end a line of text.
const BLOCK_TAGS: &[&str] = &[
    "p",
    "div",
    "br",
    "li",
    "ul",
    "ol",
    "tr",
    "table",
    "section",
    "article",
    "header",
    "footer",
    "blockquote",
    "pre",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hr",
    "dt",
    "dd",
    "figcaption",
];

/// The visible text of an HTML page: tags dropped, scripts and styles removed,
/// block elements turned into line breaks, entities decoded.
pub fn html_to_text(html: &str) -> String {
    let mut out = String::new();
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        out.push_str(&decode_entities(&rest[..open]));
        let tail = &rest[open..];
        if let Some(comment) = tail.strip_prefix("<!--") {
            rest = comment.find("-->").map_or("", |e| &comment[e + 3..]);
            continue;
        }
        let Some(close) = tail.find('>') else {
            rest = "";
            break;
        };
        let tag = &tail[1..close];
        let after = &tail[close + 1..];
        let name = tag
            .trim_start_matches('/')
            .split(|c: char| c.is_whitespace() || c == '/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if !tag.starts_with('/') && (name == "script" || name == "style") {
            let end_tag = format!("</{name}");
            let lower = after.to_ascii_lowercase();
            rest = match lower.find(&end_tag) {
                Some(e) => after[e..].find('>').map_or("", |g| &after[e + g + 1..]),
                None => "",
            };
            continue;
        }
        if BLOCK_TAGS.contains(&name.as_str()) {
            out.push('\n');
        }
        rest = after;
    }
    out.push_str(&decode_entities(rest));
    out
}

pub(super) fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let tail = &rest[amp + 1..];
        let decoded = tail.find(';').filter(|&e| e <= 8).and_then(|semi| {
            let ch = match &tail[..semi] {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => ' ',
                num if num.starts_with('#') => {
                    let digits = &num[1..];
                    let code = match digits.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => digits.parse().ok()?,
                    };
                    char::from_u32(code)?
                }
                _ => return None,
            };
            Some((ch, semi))
        });
        match decoded {
            Some((ch, semi)) => {
                out.push(ch);
                rest = &tail[semi + 1..];
            }
            None => {
                out.push('&');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}
