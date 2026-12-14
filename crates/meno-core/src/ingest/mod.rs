//! Turning the user's note files into text: one extractor per format, a
//! chunker, and the one function that adds a note to a deck.
//!
//! Only the extracted text is kept; the original file is not copied. Images
//! go through a vision model, because a text model cannot read them.

use std::io::Read;
use std::path::{Path, PathBuf};

use base64::Engine;

use crate::llm::{Llm, LlmError, Message};
use crate::notes::NoteId;
use crate::store::{DeckId, Store, StoreError};

/// Files larger than this are refused before they are read.
pub const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;

/// Chunks aim for this many characters and never exceed twice as many.
const CHUNK_TARGET: usize = 1500;

#[derive(Debug, thiserror::Error)]
pub enum IngestError {
    #[error(
        "{0}: this kind of file is not supported (use md, txt, pdf, docx, html, epub, png or jpg)"
    )]
    Unsupported(String),
    #[error("{0}: no text found")]
    NoText(String),
    #[error("{0}: to read images and scans, choose a \"Model for images & scans\" in Settings")]
    NoVisionModel(String),
    #[error("{0}: file is too large (over 50 MB)")]
    TooLarge(String),
    #[error("{name}: {why}")]
    Unreadable { name: String, why: String },
    #[error("{name}: your image model failed: {source}")]
    Vision {
        name: String,
        #[source]
        source: LlmError,
    },
    #[error("{0}")]
    Store(#[from] StoreError),
}

pub type Result<T> = std::result::Result<T, IngestError>;

/// The text of one note file, ready to be stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extracted {
    pub filename: String,
    pub text: String,
    /// Read from an image by a model, so worth showing to the user before it is saved.
    pub from_image: bool,
    /// Something the user should know about, such as pages that could not be read.
    pub warning: Option<String>,
}

/// What kind of file this is, by its extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Text,
    Html,
    Pdf,
    Docx,
    Epub,
    Image(&'static str),
}

fn format_of(filename: &str) -> Option<Format> {
    let ext = Path::new(filename)
        .extension()?
        .to_str()?
        .to_ascii_lowercase();
    Some(match ext.as_str() {
        "md" | "markdown" | "txt" | "text" => Format::Text,
        "html" | "htm" | "xhtml" => Format::Html,
        "pdf" => Format::Pdf,
        "docx" => Format::Docx,
        "epub" => Format::Epub,
        "png" => Format::Image("image/png"),
        "jpg" | "jpeg" => Format::Image("image/jpeg"),
        _ => return None,
    })
}

/// Whether Meno can read a file with this name.
pub fn is_supported(filename: &str) -> bool {
    format_of(filename).is_some()
}

/// Extract the text of one file's bytes, reading pictures with the vision model
/// if there is one (and no OCR).
pub fn extract(filename: &str, bytes: &[u8], vision: Option<&dyn Llm>) -> Result<Extracted> {
    extract_with(filename, bytes, &Readers::vision_only(vision))
}

/// Extract the text of one file's bytes. Pictures are read by OCR when there is
/// an engine, with the vision model as the fallback for what OCR cannot read.
pub fn extract_with(filename: &str, bytes: &[u8], readers: &Readers) -> Result<Extracted> {
    let name = filename.to_string();
    let unreadable = |why: String| IngestError::Unreadable {
        name: name.clone(),
        why,
    };
    let format = format_of(filename).ok_or_else(|| IngestError::Unsupported(name.clone()))?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(IngestError::TooLarge(name));
    }
    let mut warning = None;
    let (text, from_image) = match format {
        Format::Text => (String::from_utf8_lossy(bytes).into_owned(), false),
        Format::Html => (html_to_text(&String::from_utf8_lossy(bytes)), false),
        Format::Pdf => {
            let pdf = crate::pdf::read(&name, bytes, readers)?;
            warning = pdf.warning;
            (pdf.text, pdf.from_image)
        }
        Format::Docx => (docx_text(bytes).map_err(unreadable)?, false),
        Format::Epub => (epub_text(bytes).map_err(unreadable)?, false),
        Format::Image(mime) => {
            let (text, from_image, warn) = read_picture(mime, bytes, &name, readers)?;
            warning = warn;
            (text, from_image)
        }
    };
    let text = tidy(&text);
    if text.is_empty() {
        return Err(IngestError::NoText(name));
    }
    Ok(Extracted {
        filename: name,
        text,
        from_image,
        warning,
    })
}

/// Read and extract a file from disk.
pub fn extract_path(path: &Path, readers: &Readers) -> Result<Extracted> {
    let filename = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let unreadable = |e: std::io::Error| IngestError::Unreadable {
        name: filename.clone(),
        why: e.to_string(),
    };
    let size = std::fs::metadata(path).map_err(unreadable)?.len();
    if size > MAX_FILE_BYTES {
        return Err(IngestError::TooLarge(filename));
    }
    let bytes = std::fs::read(path).map_err(unreadable)?;
    extract_with(&filename, &bytes, readers)
}

/// Chunk an extracted note and store it in a deck, replacing an earlier note
/// of the same name.
pub fn add_note(store: &mut Store, deck: DeckId, note: &Extracted) -> Result<NoteId> {
    let chunks = chunk(&note.text);
    Ok(store.add_note(deck, &note.filename, &note.text, &chunks)?)
}

/// The files to add for a list of paths: files as given, directories walked
/// recursively. Unsupported files inside a directory are skipped and
/// reported; an unsupported file named directly is reported as an error later
/// by `extract_path`.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Gathered {
    pub files: Vec<PathBuf>,
    /// Files in directories that were skipped because Meno cannot read them.
    pub skipped: Vec<PathBuf>,
}

pub fn gather(paths: &[PathBuf]) -> std::io::Result<Gathered> {
    let mut out = Gathered::default();
    for p in paths {
        if p.is_dir() {
            walk(p, &mut out)?;
        } else {
            out.files.push(p.clone());
        }
    }
    Ok(out)
}

fn walk(dir: &Path, out: &mut Gathered) -> std::io::Result<()> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)?.collect::<std::io::Result<_>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let path = e.path();
        let hidden = e.file_name().to_string_lossy().starts_with('.');
        if hidden {
            continue;
        }
        if path.is_dir() {
            walk(&path, out)?;
        } else if is_supported(&e.file_name().to_string_lossy()) {
            out.files.push(path);
        } else {
            out.skipped.push(path);
        }
    }
    Ok(())
}

// ------------------------------------------------------------- extractors

fn zip_archive(
    bytes: &[u8],
) -> std::result::Result<zip::ZipArchive<std::io::Cursor<&[u8]>>, String> {
    zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| format!("not a valid file: {e}"))
}

/// How much text may be unpacked from one zip-based file (a Word file, an
/// EPUB) in all. Each entry is also held to this, so a small file that unpacks
/// to gigabytes is refused instead of filling memory.
const MAX_UNPACKED_BYTES: u64 = 200 * 1024 * 1024;

fn zip_entry_text(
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

fn docx_text(bytes: &[u8]) -> std::result::Result<String, String> {
    let mut zip = zip_archive(bytes)?;
    let mut budget = MAX_UNPACKED_BYTES;
    let xml = zip_entry_text(&mut zip, "word/document.xml", &mut budget)?;
    Ok(docx_xml_to_text(&xml))
}

/// The text of a Word document body: the contents of `<w:t>` runs, with a
/// line break at the end of each paragraph and at each `<w:br/>` or `<w:tab/>`.
fn docx_xml_to_text(xml: &str) -> String {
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

fn epub_text(bytes: &[u8]) -> std::result::Result<String, String> {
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

fn decode_entities(s: &str) -> String {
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

/// The longest side, in pixels, an image keeps when sent to the vision model.
/// Vision models shrink anything larger themselves, so the extra pixels only
/// cost upload time and memory; this is still enough to read small print.
pub const MAX_IMAGE_SIDE: u32 = 1800;
fn too_many_pixels(w: u32, h: u32, max: u64) -> bool {
    u64::from(w) * u64::from(h) > max
}

/// The most pixels of a picture that will be decoded. A file under the size
/// limit can still claim a canvas of tens of thousands of pixels each way, which
/// would take gigabytes to unpack.
const MAX_IMAGE_PIXELS: u64 = 120_000_000;

/// Make an image cheap to send: apply its EXIF rotation (phone photos are
/// often stored sideways, which a model reads badly) and shrink it to
/// `MAX_IMAGE_SIDE`. An image that needs neither is passed through untouched.
/// Returns the MIME type and bytes to send.
fn prepare_image(
    mime: &'static str,
    bytes: &[u8],
) -> std::result::Result<(&'static str, Vec<u8>), String> {
    use image::{ImageDecoder, ImageFormat, ImageReader};
    let bad = |e: image::ImageError| format!("the image could not be read: {e}");
    let reader = ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let format = reader.format().unwrap_or(if mime == "image/png" {
        ImageFormat::Png
    } else {
        ImageFormat::Jpeg
    });
    let mut decoder = reader.into_decoder().map_err(bad)?;
    let (w, h) = decoder.dimensions();
    if too_many_pixels(w, h, MAX_IMAGE_PIXELS) {
        return Err(format!(
            "the image is {w} x {h} pixels, larger than Meno will read"
        ));
    }
    let orientation = decoder.orientation().map_err(bad)?;
    let upright = orientation == image::metadata::Orientation::NoTransforms;
    if upright && w.max(h) <= MAX_IMAGE_SIDE {
        return Ok((mime, bytes.to_vec()));
    }
    let mut img = image::DynamicImage::from_decoder(decoder).map_err(bad)?;
    img.apply_orientation(orientation);
    let (sent, out) = finish_image(img, format == ImageFormat::Png)?;
    // Only shrinking can make the file bigger than it was; then keep the original.
    if upright && out.len() >= bytes.len() {
        return Ok((mime, bytes.to_vec()));
    }
    Ok((sent, out))
}

/// Shrink a picture to `MAX_IMAGE_SIDE` if it is larger and encode it, as PNG
/// (sharp edges, for screenshots) or JPEG at quality 85 (for photos and scans).
pub(crate) fn finish_image(
    mut img: image::DynamicImage,
    png: bool,
) -> std::result::Result<(&'static str, Vec<u8>), String> {
    use image::ImageFormat;
    let bad = |e: image::ImageError| format!("the image could not be read: {e}");
    if img.width().max(img.height()) > MAX_IMAGE_SIDE {
        img = img.resize(
            MAX_IMAGE_SIDE,
            MAX_IMAGE_SIDE,
            image::imageops::FilterType::Triangle,
        );
    }
    let mut out = Vec::new();
    if png {
        img.write_to(&mut std::io::Cursor::new(&mut out), ImageFormat::Png)
            .map_err(bad)?;
        Ok(("image/png", out))
    } else {
        // JPEG has no alpha channel.
        let rgb = image::DynamicImage::ImageRgb8(img.to_rgb8());
        let enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85);
        rgb.write_with_encoder(enc).map_err(bad)?;
        Ok(("image/jpeg", out))
    }
}

fn read_image(
    llm: &dyn Llm,
    gate: &Gate,
    mime: &'static str,
    bytes: &[u8],
    name: &str,
) -> Result<String> {
    let (mime, bytes) = prepare_image(mime, bytes).map_err(|why| IngestError::Unreadable {
        name: name.to_string(),
        why,
    })?;
    transcribe(llm, gate, mime, &bytes).map_err(|e| match e {
        VisionFailure::Model(source) => IngestError::Vision {
            name: name.to_string(),
            source,
        },
    })
}

/// Why a picture could not be turned into text.
pub(crate) enum VisionFailure {
    Model(LlmError),
}

impl std::fmt::Display for VisionFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VisionFailure::Model(e) => write!(f, "your image model failed: {e}"),
        }
    }
}

/// Ask the vision model to transcribe one prepared picture. The `gate` holds
/// back all but a few at once, so a server that handles one request at a time
/// is not flooded.
pub(crate) fn transcribe(
    llm: &dyn Llm,
    gate: &Gate,
    mime: &str,
    bytes: &[u8],
) -> std::result::Result<String, VisionFailure> {
    let url = format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    );
    let msgs = [
        Message::system(
            "You turn an image of study material into text. Transcribe all the text exactly, \
             keeping headings and lists. Write mathematics as TeX between dollar signs. For a \
             diagram, chart or figure, describe what it shows and every label on it. Reply with \
             only the text, no commentary.",
        ),
        Message::user_with_images("Transcribe this image.", vec![url]),
    ];
    let _slot = gate.enter();
    // A model that thinks too long can come back with nothing; a second try usually works.
    match llm.complete(&msgs) {
        Err(LlmError::BadResponse(_)) => llm.complete(&msgs),
        other => other,
    }
    .map_err(VisionFailure::Model)
}

/// Lets only so many vision requests run at once.
pub(crate) struct Gate {
    busy: std::sync::Mutex<usize>,
    free: std::sync::Condvar,
    capacity: usize,
}

pub(crate) struct Slot<'a>(&'a Gate);

impl Gate {
    pub(crate) fn new(capacity: usize) -> Gate {
        Gate {
            busy: std::sync::Mutex::new(0),
            free: std::sync::Condvar::new(),
            capacity: capacity.max(1),
        }
    }

    pub(crate) fn enter(&self) -> Slot<'_> {
        let mut busy = self.busy.lock().unwrap_or_else(|e| e.into_inner());
        while *busy >= self.capacity {
            busy = self.free.wait(busy).unwrap_or_else(|e| e.into_inner());
        }
        *busy += 1;
        Slot(self)
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        *self.0.busy.lock().unwrap_or_else(|e| e.into_inner()) -= 1;
        self.0.free.notify_one();
    }
}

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

#[cfg(test)]
mod tests;

// ------------------------------------------------------------------ readers

/// How scanned pages and pictures are read: OCR first, the vision model for
/// what OCR cannot read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OcrPolicy {
    /// A page read with less confidence than this is sent to the vision model.
    pub min_confidence: f32,
    /// At most this many pages of one file go to the vision model.
    pub vision_pages: usize,
    /// Pages OCR reads at once.
    pub workers: usize,
    /// Vision requests in flight at once.
    pub vision_slots: usize,
}

impl Default for OcrPolicy {
    fn default() -> Self {
        OcrPolicy::from_config(&crate::config::Config::default())
    }
}

impl OcrPolicy {
    pub fn from_config(cfg: &crate::config::Config) -> OcrPolicy {
        let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
        OcrPolicy {
            min_confidence: cfg.ocr.min_confidence,
            vision_pages: cfg.ocr.vision_pages,
            // One page per core: Tesseract runs single-threaded, so a page per
            // core keeps them all busy (a 22-page scan on 24 cores is one
            // round, not three). OCR processes are held to one per core
            // across all files at once (see `ocr`), so this cannot oversubscribe.
            workers: if cfg.ocr.workers == 0 {
                cores
            } else {
                cfg.ocr.workers
            },
            vision_slots: cfg.llm.vision_parallel.max(1),
        }
    }

    /// How many files are read at once. Pages of a scanned PDF are read at
    /// once too, so a few files at a time keep the cores busy without
    /// piling up more OCR processes than there are cores.
    fn files_at_once(&self) -> usize {
        self.workers.clamp(1, 4)
    }
}

/// What a read may use. Borrowed, so one set serves every file of a batch.
pub struct Readers<'a> {
    pub vision: Option<&'a dyn Llm>,
    pub ocr: Option<&'a dyn crate::ocr::PageOcr>,
    /// Why there is no OCR, if there is none: shown when the slow path is used.
    pub ocr_missing: Option<String>,
    pub policy: OcrPolicy,
    pub(crate) gate: Gate,
}

impl<'a> Readers<'a> {
    pub fn new(
        vision: Option<&'a dyn Llm>,
        ocr: Option<&'a dyn crate::ocr::PageOcr>,
        policy: OcrPolicy,
    ) -> Self {
        Readers {
            vision,
            ocr,
            ocr_missing: None,
            policy,
            gate: Gate::new(policy.vision_slots),
        }
    }

    /// No OCR: pictures go to the vision model, as in the first version.
    pub fn vision_only(vision: Option<&'a dyn Llm>) -> Self {
        Readers::new(vision, None, OcrPolicy::default())
    }
}

/// The owned form of [`Readers`], for handing to a background thread.
#[derive(Clone)]
pub struct ReaderKit {
    vision: Option<std::sync::Arc<dyn Llm>>,
    ocr: Option<std::sync::Arc<dyn crate::ocr::PageOcr>>,
    ocr_missing: Option<String>,
    policy: OcrPolicy,
}

impl ReaderKit {
    /// Set up from the settings: finds Tesseract (once per program and
    /// language set) and keeps the reason when there is none.
    pub fn new(cfg: &crate::config::Config, vision: Option<std::sync::Arc<dyn Llm>>) -> Self {
        let (ocr, ocr_missing) = match crate::ocr::Tesseract::detect(&cfg.ocr) {
            Ok(t) => (
                Some(std::sync::Arc::new(t) as std::sync::Arc<dyn crate::ocr::PageOcr>),
                None,
            ),
            Err(why) => (None, Some(why)),
        };
        ReaderKit {
            vision,
            ocr,
            ocr_missing,
            policy: OcrPolicy::from_config(cfg),
        }
    }

    pub fn readers(&self) -> Readers<'_> {
        let mut r = Readers::new(self.vision.as_deref(), self.ocr.as_deref(), self.policy);
        r.ocr_missing = self.ocr_missing.clone();
        r
    }
}

/// The error for a picture that nothing can read: say why there is no OCR, and
/// what to set up.
pub(crate) fn no_reader(name: &str, readers: &Readers) -> IngestError {
    match &readers.ocr_missing {
        Some(why) => IngestError::Unreadable {
            name: name.to_string(),
            why: format!(
                "{why}, and no \"Model for images & scans\" is chosen in Settings, so this scan cannot be read"
            ),
        },
        None => IngestError::NoVisionModel(name.to_string()),
    }
}

/// Print stage timings to stderr when `MENO_TRACE_INGEST` is set, to see where
/// reading notes spends its time.
pub(crate) fn trace(what: impl FnOnce() -> String) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ON.get_or_init(|| std::env::var_os("MENO_TRACE_INGEST").is_some()) {
        eprintln!("[ingest] {}", what());
    }
}

/// An image upright (its EXIF rotation applied) and decoded.
pub(crate) fn decode_upright(bytes: &[u8]) -> std::result::Result<image::DynamicImage, String> {
    use image::{ImageDecoder, ImageReader};
    let bad = |e: image::ImageError| format!("the image could not be read: {e}");
    let reader = ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut decoder = reader.into_decoder().map_err(bad)?;
    let orientation = decoder.orientation().map_err(bad)?;
    let mut img = image::DynamicImage::from_decoder(decoder).map_err(bad)?;
    img.apply_orientation(orientation);
    Ok(img)
}

/// Read a picture file: with OCR if there is an engine, falling back to the
/// vision model for what OCR cannot read. Returns the text, whether a model
/// wrote it, and a warning.
fn read_picture(
    mime: &'static str,
    bytes: &[u8],
    name: &str,
    readers: &Readers,
) -> Result<(String, bool, Option<String>)> {
    let unreadable = |why: String| IngestError::Unreadable {
        name: name.to_string(),
        why,
    };
    let vision = |why: Option<String>| -> Result<(String, bool, Option<String>)> {
        let llm = readers.vision.ok_or_else(|| no_reader(name, readers))?;
        let text = read_image(llm, &readers.gate, mime, bytes, name)?;
        Ok((text, true, why))
    };
    let Some(ocr) = readers.ocr else {
        return vision(None);
    };
    let started = std::time::Instant::now();
    let img = decode_upright(bytes).map_err(unreadable)?;
    let read = ocr.read(&img);
    trace(|| format!("{name}: OCR {:?}", started.elapsed()));
    match read.map(|p| crate::ocr::classify(p, readers.policy.min_confidence)) {
        Ok(crate::ocr::Verdict::Blank) => Err(IngestError::NoText(name.to_string())),
        Ok(crate::ocr::Verdict::Confident(p)) => Ok((p.text, false, None)),
        Ok(crate::ocr::Verdict::Unsure(p)) => {
            if readers.vision.is_some() {
                vision(None)
            } else if p.words > 0 {
                Ok((
                    p.text,
                    false,
                    Some(
                        "hard to read: choose a \"Model for images & scans\" in Settings to read it better"
                            .into(),
                    ),
                ))
            } else {
                Err(IngestError::NoVisionModel(name.to_string()))
            }
        }
        Err(why) if readers.vision.is_some() => {
            let (t, m, _) = vision(None)?;
            Ok((
                t,
                m,
                Some(format!(
                    "Text recognition failed ({why}); read with your image model"
                )),
            ))
        }
        Err(why) => Err(unreadable(why)),
    }
}

// ------------------------------------------------------------ adding batches

/// Where a note's bytes come from: a file on disk, or an upload already in memory.
#[derive(Debug, Clone)]
pub enum NoteSource {
    Path(PathBuf),
    Bytes { filename: String, bytes: Vec<u8> },
}

/// Read and extract one source.
pub fn extract_source(src: &NoteSource, readers: &Readers) -> Result<Extracted> {
    match src {
        NoteSource::Path(p) => extract_path(p, readers),
        NoteSource::Bytes { filename, bytes } => extract_with(filename, bytes, readers),
    }
}

/// Extract every source. Failures are kept per file, as messages, so one bad
/// file does not stop the rest.
pub fn extract_all(
    sources: &[NoteSource],
    readers: &Readers,
) -> Vec<std::result::Result<Extracted, String>> {
    // Several files at a time. Reading a scanned page is mostly OCR on a core of
    // its own, and the vision model, when it is needed, is held to its own limit.
    par_map(sources, readers.policy.files_at_once(), |s| {
        extract_source(s, readers).map_err(|e| e.to_string())
    })
}

/// Map `f` over `items` on `workers` threads, keeping the order of `items`.
pub(crate) fn par_map<T: Sync, R: Send>(
    items: &[T],
    workers: usize,
    f: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    let workers = workers.max(1).min(items.len());
    if workers <= 1 {
        return items.iter().map(f).collect();
    }
    let next = AtomicUsize::new(0);
    let slots: Mutex<Vec<Option<R>>> = Mutex::new((0..items.len()).map(|_| None).collect());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(item) = items.get(i) else { return };
                let r = f(item);
                slots.lock().unwrap_or_else(|e| e.into_inner())[i] = Some(r);
            });
        }
    });
    slots
        .into_inner()
        .unwrap_or_else(|e| e.into_inner())
        .into_iter()
        .map(|r| r.expect("every item was mapped"))
        .collect()
}

/// What happened when a batch of extracted notes was added to a deck.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Added {
    /// File names stored.
    pub stored: Vec<String>,
    /// Notes read from images, held back for the user to check before they are saved.
    pub to_confirm: Vec<Extracted>,
    /// Files that could not be added, with why.
    pub failed: Vec<String>,
    /// Things worth knowing about notes that were added, such as skipped pages.
    pub warnings: Vec<String>,
}

/// Store the extracted notes of a batch. Text notes are saved at once; notes
/// read from images are returned in `to_confirm`, because a model read them
/// and the user should see the text first.
pub fn store_batch(
    store: &mut Store,
    deck: DeckId,
    batch: Vec<std::result::Result<Extracted, String>>,
) -> Added {
    let mut out = Added::default();
    for item in batch {
        match item {
            Err(e) => out.failed.push(e),
            // Only a picture is held for checking. A PDF read by a model goes straight
            // into the notes (it can run to hundreds of pages, and a note that is
            // not in the list looks lost); its warning says a model read it.
            Ok(note)
                if note.from_image
                    && matches!(format_of(&note.filename), Some(Format::Image(_))) =>
            {
                if let Some(w) = &note.warning {
                    out.warnings.push(format!("{}: {w}", note.filename));
                }
                out.to_confirm.push(note);
            }
            Ok(note) => match add_note(store, deck, &note) {
                Ok(_) => {
                    if let Some(w) = &note.warning {
                        out.warnings.push(format!("{}: {w}", note.filename));
                    }
                    out.stored.push(note.filename);
                }
                Err(e) => out.failed.push(e.to_string()),
            },
        }
    }
    out
}

#[cfg(test)]
mod batch_tests;

#[cfg(test)]
pub(crate) mod test_support;

#[cfg(test)]
mod image_tests;

#[cfg(test)]
mod retry_tests;

#[cfg(test)]
mod picture_ocr_tests;
