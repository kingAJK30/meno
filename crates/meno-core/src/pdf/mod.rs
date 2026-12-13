//! Reading PDFs: the text layer when there is one, and, for pages that are
//! only a picture of text (a scan), OCR, with the vision model as a fallback
//! for pages OCR cannot read.
//!
//! A scanned page is one big image inside the PDF. Rather than draw pages, we
//! take that image out, which needs no rendering library: JPEG data is decoded,
//! and uncompressed or Flate-compressed pixels are rebuilt. Other image
//! encodings (JBIG2, CCITT, JPEG 2000, palettes) are reported by name.

use std::time::Instant;

use image::DynamicImage;
use lopdf::{Document, Object, ObjectId};

use crate::ingest::{self, IngestError, Readers};

use crate::ocr::{self, OcrPage, Verdict};

/// A page with fewer characters than this has no usable text layer.
const MIN_PAGE_CHARS: usize = 20;

/// At most this many scanned pages are read from one PDF; the rest are
/// reported, not silently dropped.
pub const MAX_SCANNED_PAGES: usize = 500;
/// The largest page picture read, in pixels. A 600 dpi A4 scan is about 35
/// million; this leaves room, and stops a PDF that claims a picture a few
/// gigabytes in size from being unpacked.
const MAX_PICTURE_PIXELS: u64 = 80_000_000;

/// Whether a Flate stream inflates to more than `limit` bytes. It counts as it
/// goes and keeps nothing, so a stream built to explode (a few kilobytes that
/// unpack to gigabytes) costs a little time and no memory. A stream that fails
/// to inflate is not "too big": the real decoder reports that.
fn inflates_beyond(data: &[u8], limit: u64) -> bool {
    use std::io::Read;
    let mut inflated = flate2::read::ZlibDecoder::new(data).take(limit + 1);
    std::io::copy(&mut inflated, &mut std::io::sink()).is_ok_and(|n| n > limit)
}

/// What reading a PDF produced.
#[derive(Debug)]
pub struct PdfText {
    pub text: String,
    /// Some pages were written by a model, so the text deserves a look first.
    pub from_image: bool,
    pub warning: Option<String>,
}

fn unreadable(name: &str, why: impl std::fmt::Display) -> IngestError {
    IngestError::Unreadable {
        name: name.to_string(),
        why: why.to_string(),
    }
}

/// The text layer of each page, in order.
fn page_texts(bytes: &[u8]) -> Result<Vec<String>, String> {
    // The PDF parser can panic on malformed files; that must not take the app down.
    std::panic::catch_unwind(|| pdf_extract::extract_text_from_mem_by_pages(bytes))
        .map_err(|_| "the PDF could not be read".to_string())?
        .map_err(|e| format!("the PDF could not be read: {e}"))
}

/// What became of one scanned page in the first pass.
enum Scan {
    /// Read; the text is kept.
    Text(String),
    /// Nothing on it.
    Blank,
    /// OCR is unsure. The picture is kept, ready for the vision model, along
    /// with whatever OCR made of it.
    Unsure {
        ocr: Option<OcrPage>,
        picture: (&'static str, Vec<u8>),
    },
    Failed(String),
}

fn list(pages: &[usize]) -> String {
    let shown: Vec<String> = pages.iter().take(8).map(|p| (p + 1).to_string()).collect();
    let more = pages.len().saturating_sub(8);
    let mut s = shown.join(", ");
    if more > 0 {
        s.push_str(&format!(" and {more} more"));
    }
    s
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

pub fn read(name: &str, bytes: &[u8], readers: &Readers) -> Result<PdfText, IngestError> {
    let started = Instant::now();
    let texts = page_texts(bytes).map_err(|why| unreadable(name, why))?;
    let texts: Vec<String> = texts.iter().map(|t| ingest::tidy(t)).collect();
    let blank: Vec<usize> = (0..texts.len())
        .filter(|&i| texts[i].chars().count() < MIN_PAGE_CHARS)
        .collect();
    let has_text = texts.iter().any(|t| !t.is_empty());
    ingest::trace(|| format!("{name}: text layer {:?}", started.elapsed()));
    let plain = |warning: Option<String>| PdfText {
        text: texts.join("\n\n"),
        from_image: false,
        warning,
    };
    if blank.is_empty() {
        return Ok(plain(None));
    }

    // Which of the pages without text have a picture to read?
    let doc = std::panic::catch_unwind(|| Document::load_mem(bytes))
        .map_err(|_| unreadable(name, "the PDF could not be read"))?
        .map_err(|e| unreadable(name, format!("the PDF could not be read: {e}")))?;
    let page_ids = doc.get_pages();
    let scanned: Vec<(usize, ObjectId)> = blank
        .iter()
        .filter_map(|&i| page_ids.get(&(i as u32 + 1)).map(|id| (i, *id)))
        .filter(|(_, id)| has_picture(&doc, *id))
        .collect();
    if scanned.is_empty() {
        // Blank pages and nothing else: the text layer is all there is.
        return if has_text {
            Ok(plain(None))
        } else {
            Err(IngestError::NoText(name.to_string()))
        };
    }
    if readers.ocr.is_none() && readers.vision.is_none() {
        let skipped = format!(
            "{} scanned page{} skipped: install text recognition (tesseract) or choose a \"Model for images & scans\" in Settings to read them",
            scanned.len(),
            plural(scanned.len())
        );
        return if has_text {
            Ok(plain(Some(skipped)))
        } else {
            Err(ingest::no_reader(name, readers))
        };
    }

    let total = scanned.len();
    let todo = &scanned[..total.min(MAX_SCANNED_PAGES)];
    let mut problems: Vec<String> = Vec::new();
    if total > todo.len() {
        problems.push(format!(
            "only the first {MAX_SCANNED_PAGES} of {total} scanned pages were read"
        ));
    }

    // First pass: every page, in parallel. With OCR this is where the time
    // goes, and it is the fast part; without it each page waits for the model.
    let scans: Vec<Scan> = match readers.ocr {
        Some(engine) => ingest::par_map(todo, readers.policy.workers, |&(i, id)| {
            let t = Instant::now();
            let scan = scan_page(&doc, id, engine, readers);
            ingest::trace(|| format!("{name}: page {} OCR {:?}", i + 1, t.elapsed()));
            scan
        }),
        None => ingest::par_map(
            todo,
            readers.policy.vision_slots,
            |&(_, id)| match page_image(&doc, id).and_then(|img| ingest::finish_image(img, false)) {
                Ok(picture) => Scan::Unsure { ocr: None, picture },
                Err(e) => Scan::Failed(e),
            },
        ),
    };

    // Second pass: the pages OCR could not read go to the image model, the
    // least confident first, up to the limit.
    let mut pages = texts;
    let mut vision_wanted: Vec<usize> = (0..scans.len())
        .filter(|&k| matches!(scans[k], Scan::Unsure { .. }))
        .collect();
    vision_wanted.sort_by(|&a, &b| {
        let conf = |k: usize| match &scans[k] {
            Scan::Unsure { ocr: Some(p), .. } => p.mean_confidence,
            _ => -1.0,
        };
        conf(a).total_cmp(&conf(b))
    });
    let limit = match readers.vision {
        Some(_) if readers.ocr.is_some() => readers.policy.vision_pages,
        Some(_) => MAX_SCANNED_PAGES,
        None => 0,
    };
    let mut sent: Vec<usize> = vision_wanted.iter().copied().take(limit).collect();
    sent.sort_unstable();
    let mut model_read = 0usize;
    if let Some(llm) = readers.vision {
        let vision_started = Instant::now();
        let replies: Vec<Result<String, String>> =
            ingest::par_map(&sent, readers.policy.vision_slots, |&k| {
                let Scan::Unsure { picture, .. } = &scans[k] else {
                    return Err("not a picture page".into());
                };
                let t = Instant::now();
                let r = ingest::transcribe(llm, &readers.gate, picture.0, &picture.1)
                    .map(|t| ingest::tidy(&t))
                    .map_err(|e| format!("page {}: {e}", todo[k].0 + 1));
                ingest::trace(|| {
                    format!("{name}: page {} vision {:?}", todo[k].0 + 1, t.elapsed())
                });
                r
            });
        ingest::trace(|| {
            format!(
                "{name}: {} page(s) to the vision model, {:?}",
                sent.len(),
                vision_started.elapsed()
            )
        });
        for (&k, r) in sent.iter().zip(replies) {
            match r {
                Ok(t) if !t.is_empty() => {
                    pages[todo[k].0] = t;
                    model_read += 1;
                }
                Ok(_) => {}
                Err(e) => problems.push(e),
            }
        }
    }

    // Everything else: keep what OCR read, and say which pages are doubtful.
    let mut doubtful: Vec<usize> = Vec::new();
    let mut ocr_read = 0usize;
    for (k, scan) in scans.iter().enumerate() {
        let page = todo[k].0;
        if pages[page].chars().count() >= MIN_PAGE_CHARS && sent.contains(&k) {
            continue; // the vision model wrote this one
        }
        match scan {
            Scan::Text(t) => {
                pages[page] = t.clone();
                ocr_read += 1;
            }
            Scan::Blank => {}
            Scan::Unsure { ocr: Some(p), .. } if !sent.contains(&k) => {
                if p.words > 0 {
                    pages[page] = p.text.clone();
                    ocr_read += 1;
                }
                doubtful.push(page);
            }
            Scan::Unsure { .. } => {}
            Scan::Failed(e) => problems.push(format!("page {}: {e}", page + 1)),
        }
    }
    if !doubtful.is_empty() {
        let reason = if readers.vision.is_some() {
            "read with low confidence (more than the image-model limit)"
        } else {
            "hard to read; choose a \"Model for images & scans\" in Settings to read them better"
        };
        problems.push(format!(
            "page{} {} {reason}",
            plural(doubtful.len()),
            list(&doubtful)
        ));
    }
    if readers.ocr.is_none() {
        if let Some(why) = &readers.ocr_missing {
            problems.push(format!(
                "scanned pages were read with your image model, which is slow: {why}"
            ));
        }
    }

    if model_read + ocr_read == 0 && !has_text {
        return Err(match problems.first() {
            Some(first) => unreadable(name, first),
            None => IngestError::NoText(name.to_string()),
        });
    }
    let warning = (!problems.is_empty()).then(|| {
        let shown: Vec<_> = problems.iter().take(3).cloned().collect();
        let more = problems.len().saturating_sub(3);
        let mut w = shown.join("; ");
        if more > 0 {
            w.push_str(&format!("; and {more} more"));
        }
        w
    });
    ingest::trace(|| {
        format!(
            "{name}: done in {:?} ({ocr_read} by OCR, {model_read} by the image model, {} doubtful)",
            started.elapsed(),
            doubtful.len()
        )
    });
    Ok(PdfText {
        text: pages
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n"),
        from_image: model_read > 0,
        warning,
    })
}

/// OCR one scanned page and decide what to do with it.
fn scan_page(doc: &Document, id: ObjectId, engine: &dyn ocr::PageOcr, readers: &Readers) -> Scan {
    let img = match page_image(doc, id) {
        Ok(i) => i,
        Err(e) => return Scan::Failed(e),
    };
    // Only a page that may go to the vision model needs encoding for it.
    let picture = |img: DynamicImage| ingest::finish_image(img, false);
    match engine.read(&img) {
        Ok(page) => match ocr::classify(page, readers.policy.min_confidence) {
            Verdict::Blank => Scan::Blank,
            Verdict::Confident(p) => Scan::Text(p.text),
            Verdict::Unsure(p) => match picture(img) {
                Ok(pic) => Scan::Unsure {
                    ocr: Some(p),
                    picture: pic,
                },
                Err(e) => Scan::Failed(e),
            },
        },
        // The engine failed on this page: let the vision model try.
        Err(_) => match picture(img) {
            Ok(pic) => Scan::Unsure {
                ocr: None,
                picture: pic,
            },
            Err(e) => Scan::Failed(e),
        },
    }
}

// ------------------------------------------------------------ page pictures

fn has_picture(doc: &Document, page: ObjectId) -> bool {
    doc.get_page_images(page).is_ok_and(|v| !v.is_empty())
}

/// The picture on a page (the biggest, if there are several), turned the right
/// way up.
fn page_image(doc: &Document, page: ObjectId) -> Result<DynamicImage, String> {
    let images = doc.get_page_images(page).map_err(|e| e.to_string())?;
    let img = images
        .iter()
        .max_by_key(|i| i.width.saturating_mul(i.height))
        .ok_or("the page has no picture")?;
    let filters: Vec<&str> = img.filters.iter().flatten().map(String::as_str).collect();
    let stream = doc
        .get_object(img.id)
        .and_then(Object::as_stream)
        .map_err(|e| e.to_string())?;
    let rotation = page_rotation(doc, page);
    let (w, h) = (img.width.max(0) as usize, img.height.max(0) as usize);
    if (w as u64).saturating_mul(h as u64) > MAX_PICTURE_PIXELS {
        return Err(format!(
            "the picture is {w} x {h} pixels, larger than Meno will read"
        ));
    }
    if indexed(img.origin_dict) {
        return Err("the picture uses a colour palette, which Meno cannot read yet".into());
    }

    let decoded = match filters.as_slice() {
        ["DCTDecode"] | ["DCT"] => {
            let decoded =
                image::load_from_memory_with_format(img.content, image::ImageFormat::Jpeg)
                    .map_err(|e| format!("the picture could not be read: {e}"))?;
            rotate(decoded, rotation)
        }
        [] | ["FlateDecode"] | ["Fl"] => {
            let raw = if filters.is_empty() {
                img.content.to_vec()
            } else {
                // At most 4 colour channels of the declared depth, plus a little.
                let bpc = u64::from(img.bits_per_component.unwrap_or(8).max(1) as u32);
                let limit = (w as u64) * (h as u64) * 4 * bpc / 8 + 65_536;
                if inflates_beyond(img.content, limit) {
                    return Err("the picture holds far more data than its size says".into());
                }
                stream.decompressed_content().map_err(|e| e.to_string())?
            };
            rotate(
                pixels(&raw, w, h, img.bits_per_component.unwrap_or(8))?,
                rotation,
            )
        }
        other => {
            return Err(format!(
                "the picture is stored as {}, which Meno cannot read yet",
                other.join("+")
            ))
        }
    };
    Ok(decoded)
}

/// A page's /Rotate, as a clockwise quarter-turn count of 0 to 3 times 90.
fn page_rotation(doc: &Document, page: ObjectId) -> i64 {
    let rot = doc
        .get_dictionary(page)
        .ok()
        .and_then(|d| d.get(b"Rotate").ok())
        .and_then(|o| o.as_i64().ok())
        .unwrap_or(0);
    rot.rem_euclid(360)
}

fn rotate(img: DynamicImage, degrees: i64) -> DynamicImage {
    match degrees {
        90 => img.rotate90(),
        180 => img.rotate180(),
        270 => img.rotate270(),
        _ => img,
    }
}

fn indexed(dict: &lopdf::Dictionary) -> bool {
    match dict.get(b"ColorSpace") {
        Ok(Object::Array(a)) => {
            matches!(a.first(), Some(Object::Name(n)) if n == b"Indexed" || n == b"I")
        }
        Ok(Object::Name(n)) => n == b"Indexed",
        _ => false,
    }
}

/// Rebuild a picture from decoded pixel bytes. The colour space is inferred
/// from how many bytes there are, which is exact for 8-bit grey, RGB and CMYK
/// and for 1-bit grey.
fn pixels(raw: &[u8], w: usize, h: usize, bpc: i64) -> Result<DynamicImage, String> {
    if w == 0 || h == 0 {
        return Err("the picture is empty".into());
    }
    let (w32, h32) = (w as u32, h as u32);
    let bad = || {
        format!(
            "the picture's pixels ({} bytes) do not fit {w}x{h} at {bpc} bits",
            raw.len()
        )
    };
    match bpc {
        8 if raw.len() == w * h * 3 => image::RgbImage::from_raw(w32, h32, raw.to_vec())
            .map(DynamicImage::ImageRgb8)
            .ok_or_else(bad),
        8 if raw.len() == w * h => image::GrayImage::from_raw(w32, h32, raw.to_vec())
            .map(DynamicImage::ImageLuma8)
            .ok_or_else(bad),
        8 if raw.len() == w * h * 4 => {
            #[allow(clippy::chunks_exact_to_as_chunks)] // as_chunks needs Rust 1.88
            let rgb: Vec<u8> = raw
                .chunks_exact(4)
                .flat_map(|p| {
                    let k = 255 - p[3] as u32;
                    [p[0], p[1], p[2]].map(|c| ((255 - c as u32) * k / 255) as u8)
                })
                .collect();
            image::RgbImage::from_raw(w32, h32, rgb)
                .map(DynamicImage::ImageRgb8)
                .ok_or_else(bad)
        }
        1 => {
            let stride = w.div_ceil(8);
            if raw.len() < stride * h {
                return Err(bad());
            }
            let mut out = Vec::with_capacity(w * h);
            for row in raw.chunks(stride).take(h) {
                for x in 0..w {
                    let bit = (row[x / 8] >> (7 - x % 8)) & 1;
                    out.push(if bit == 1 { 255 } else { 0 });
                }
            }
            image::GrayImage::from_raw(w32, h32, out)
                .map(DynamicImage::ImageLuma8)
                .ok_or_else(bad)
        }
        _ => Err(bad()),
    }
}

#[cfg(test)]
mod tests;
