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
mod tests {
    use super::*;
    use crate::ingest::Readers;
    use crate::llm::{FakeLlm, Llm, LlmError, Message};
    use std::io::Write;

    type Picture = Option<(u32, u32, &'static str, Vec<u8>)>;

    /// A one-page-per-picture PDF built by hand. Each page is
    /// `(text, Some((width, height, filter, data)))`.
    fn build_pdf(pages: &[(&str, Picture)], rotate: i64) -> Vec<u8> {
        let mut out: Vec<u8> = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        let mut obj = |out: &mut Vec<u8>, body: Vec<u8>| {
            offsets.push(out.len());
            let n = offsets.len();
            out.extend(format!("{n} 0 obj\n").bytes());
            out.extend(body);
            out.extend(b"\nendobj\n");
        };
        // 1 catalog, 2 pages, 3 font, then per page: page, contents, [image]
        let kids: Vec<String> = {
            let mut next = 4;
            pages
                .iter()
                .map(|(_, img)| {
                    let id = next;
                    next += if img.is_some() { 3 } else { 2 };
                    format!("{id} 0 R")
                })
                .collect()
        };
        obj(&mut out, b"<</Type/Catalog/Pages 2 0 R>>".to_vec());
        obj(
            &mut out,
            format!(
                "<</Type/Pages/Kids[{}]/Count {}>>",
                kids.join(" "),
                pages.len()
            )
            .into_bytes(),
        );
        obj(
            &mut out,
            b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".to_vec(),
        );
        let mut id = 4;
        for (text, img) in pages {
            let xobj = match img {
                Some(_) => format!("/XObject<</Im0 {} 0 R>>", id + 2),
                None => String::new(),
            };
            obj(
                &mut out,
                format!(
                    "<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 400]/Rotate {rotate}/Contents {} 0 R/Resources<</Font<</F1 3 0 R>>{xobj}>>>>",
                    id + 1
                )
                .into_bytes(),
            );
            let mut s = String::new();
            if !text.is_empty() {
                s.push_str(&format!("BT /F1 12 Tf 10 300 Td ({text}) Tj ET "));
            }
            if img.is_some() {
                s.push_str("q 300 0 0 400 0 0 cm /Im0 Do Q");
            }
            let mut body = format!("<</Length {}>>\nstream\n{s}\nendstream", s.len()).into_bytes();
            obj(&mut out, std::mem::take(&mut body));
            if let Some((w, h, filter, data)) = img {
                let mut body = format!(
                    "<</Type/XObject/Subtype/Image/Width {w}/Height {h}/ColorSpace/DeviceRGB/BitsPerComponent 8/Filter/{filter}/Length {}>>\nstream\n",
                    data.len()
                )
                .into_bytes();
                body.extend(data);
                body.extend(b"\nendstream");
                obj(&mut out, body);
            }
            id += if img.is_some() { 3 } else { 2 };
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).bytes());
        for o in &offsets {
            out.extend(format!("{o:010} 00000 n \n").bytes());
        }
        out.extend(
            format!(
                "trailer<</Root 1 0 R/Size {}>>\nstartxref\n{xref}\n%%EOF\n",
                offsets.len() + 1
            )
            .bytes(),
        );
        out
    }

    fn flate(raw: &[u8]) -> Vec<u8> {
        // Stored (uncompressed) deflate blocks inside a zlib wrapper: valid Flate data
        // without needing a compressor.
        let mut out = vec![0x78, 0x01];
        let mut chunks = raw.chunks(65535).peekable();
        if chunks.peek().is_none() {
            out.extend([1, 0, 0, 0xff, 0xff]);
        }
        while let Some(c) = chunks.next() {
            out.push(u8::from(chunks.peek().is_none()));
            out.extend((c.len() as u16).to_le_bytes());
            out.extend((!(c.len() as u16)).to_le_bytes());
            out.extend(c);
        }
        let (mut a, mut b) = (1u32, 0u32);
        for &x in raw {
            a = (a + x as u32) % 65521;
            b = (b + a) % 65521;
        }
        out.extend(((b << 16) | a).to_be_bytes());
        out
    }

    fn rgb(w: u32, h: u32) -> Vec<u8> {
        (0..w * h * 3).map(|i| (i % 251) as u8).collect()
    }

    fn jpeg(w: u32, h: u32) -> Vec<u8> {
        crate::ingest::test_support::encode(w, h, image::ImageFormat::Jpeg)
    }

    fn scan(w: u32, h: u32) -> Picture {
        Some((w, h, "FlateDecode", flate(&rgb(w, h))))
    }

    #[test]
    fn a_pdf_with_text_is_read_without_the_model() {
        let pdf = build_pdf(&[("Mitochondria make ATP in every cell.", None)], 0);
        let llm = FakeLlm::ok([]);
        let got = read("t.pdf", &pdf, &Readers::vision_only(Some(&llm))).unwrap();
        assert!(got.text.contains("Mitochondria make ATP"), "{}", got.text);
        assert!(!got.from_image && got.warning.is_none());
        assert!(llm.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn a_scanned_pdf_is_read_page_by_page_through_the_vision_model() {
        let pdf = build_pdf(&[("", scan(40, 60)), ("", scan(40, 60))], 0);
        let llm = FakeLlm::ok(["Hola. Me llamo Ana.", "Buenos dias."]);
        let got = read("scan.pdf", &pdf, &Readers::vision_only(Some(&llm))).unwrap();
        assert!(got.from_image, "model-read text is flagged for review");
        assert!(got.warning.is_none(), "{:?}", got.warning);
        assert!(got.text.contains("Me llamo Ana") && got.text.contains("Buenos dias"));
        let seen = llm.seen.lock().unwrap();
        assert_eq!(seen.len(), 2, "one call per page");
        assert!(seen[0][1].images[0].starts_with("data:image/jpeg;base64,"));
    }

    #[test]
    fn jpeg_pages_are_decoded_and_big_ones_are_shrunk() {
        let small = jpeg(80, 100);
        let pdf = build_pdf(&[("", Some((80, 100, "DCTDecode", small.clone())))], 0);
        let llm = FakeLlm::ok(["page"]);
        read("j.pdf", &pdf, &Readers::vision_only(Some(&llm))).unwrap();
        let sent = llm.seen.lock().unwrap()[0][1].images[0].clone();
        let b64 = sent.strip_prefix("data:image/jpeg;base64,").unwrap();
        let bytes =
            base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64).unwrap();
        let img = image::load_from_memory(&bytes).unwrap();
        assert_eq!(
            (img.width(), img.height()),
            (80, 100),
            "a small picture keeps its size"
        );

        let big = jpeg(2400, 1000);
        let pdf = build_pdf(&[("", Some((2400, 1000, "DCTDecode", big)))], 0);
        let llm = FakeLlm::ok(["page"]);
        read("j.pdf", &pdf, &Readers::vision_only(Some(&llm))).unwrap();
        let sent = llm.seen.lock().unwrap()[0][1].images[0].clone();
        let b64 = sent.strip_prefix("data:image/jpeg;base64,").unwrap();
        let bytes =
            base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64).unwrap();
        let img = image::load_from_memory(&bytes).unwrap();
        assert_eq!(img.width(), ingest::MAX_IMAGE_SIDE);
    }

    #[test]
    fn a_rotated_page_is_turned_upright() {
        let pdf = build_pdf(&[("", scan(30, 90))], 90);
        let llm = FakeLlm::ok(["page"]);
        read("r.pdf", &pdf, &Readers::vision_only(Some(&llm))).unwrap();
        let sent = llm.seen.lock().unwrap()[0][1].images[0].clone();
        let b64 = sent.strip_prefix("data:image/jpeg;base64,").unwrap();
        let bytes =
            base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64).unwrap();
        let img = image::load_from_memory(&bytes).unwrap();
        assert_eq!((img.width(), img.height()), (90, 30));
    }

    #[test]
    fn a_mixed_pdf_reads_text_pages_directly_and_scanned_ones_with_the_model() {
        let pdf = build_pdf(
            &[
                ("This page has a real text layer in it.", None),
                ("", scan(40, 60)),
            ],
            0,
        );
        let llm = FakeLlm::ok(["Texto escaneado."]);
        let got = read("m.pdf", &pdf, &Readers::vision_only(Some(&llm))).unwrap();
        assert!(got.text.contains("real text layer") && got.text.contains("Texto escaneado"));
        assert_eq!(
            llm.seen.lock().unwrap().len(),
            1,
            "only the scan costs a call"
        );
        // Order of pages is kept.
        assert!(got.text.find("real text").unwrap() < got.text.find("Texto").unwrap());
    }

    #[test]
    fn without_a_vision_model_a_scan_says_what_to_set_and_a_mixed_pdf_keeps_its_text() {
        let scanned = build_pdf(&[("", scan(40, 60))], 0);
        let err = read("s.pdf", &scanned, &Readers::vision_only(None)).unwrap_err();
        assert!(matches!(err, IngestError::NoVisionModel(_)));
        assert!(err.to_string().contains("Model for images"), "{err}");

        let mixed = build_pdf(
            &[("A page with real text on it.", None), ("", scan(40, 60))],
            0,
        );
        let got = read("m.pdf", &mixed, &Readers::vision_only(None)).unwrap();
        assert!(got.text.contains("real text"));
        assert!(got.warning.unwrap().contains("scanned page skipped"));
    }

    #[test]
    fn a_page_the_model_fails_on_is_reported_and_the_rest_are_kept() {
        let pdf = build_pdf(&[("", scan(40, 60)), ("", scan(40, 60))], 0);
        let llm = FakeLlm::new([
            Ok("First page.".to_string()),
            Err(LlmError::Unreachable("gone".into())),
        ]);
        let got = read("p.pdf", &pdf, &Readers::vision_only(Some(&llm))).unwrap();
        assert!(got.text.contains("First page."));
        assert!(got.warning.unwrap().contains("page"));
        let none = FakeLlm::new([
            Err(LlmError::Unreachable("gone".into())),
            Err(LlmError::Unreachable("gone".into())),
        ]);
        assert!(
            read("p.pdf", &pdf, &Readers::vision_only(Some(&none))).is_err(),
            "nothing readable is an error"
        );
    }

    #[test]
    fn unsupported_picture_encodings_are_named() {
        let pdf = build_pdf(&[("", Some((10, 10, "JBIG2Decode", vec![0; 10])))], 0);
        let llm = FakeLlm::ok(["unused"]);
        let err = read("b.pdf", &pdf, &Readers::vision_only(Some(&llm))).unwrap_err();
        assert!(err.to_string().contains("JBIG2Decode"), "{err}");
        assert!(llm.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn pixels_of_each_depth_are_rebuilt() {
        assert_eq!(
            pixels(&[0; 12], 2, 2, 8).unwrap().to_rgb8().dimensions(),
            (2, 2)
        );
        assert_eq!(
            pixels(&[0; 4], 2, 2, 8).unwrap().to_rgb8().dimensions(),
            (2, 2)
        );
        let cmyk = pixels(&[0, 0, 0, 0, 0, 0, 0, 255], 2, 1, 8)
            .unwrap()
            .to_rgb8();
        assert_eq!(cmyk.get_pixel(0, 0).0, [255, 255, 255], "no ink is white");
        assert_eq!(cmyk.get_pixel(1, 0).0, [0, 0, 0], "full black is black");
        // 1 bit: 10 pixels wide, so two bytes per row.
        let bits = pixels(&[0b1010_0000, 0b1100_0000], 10, 1, 1)
            .unwrap()
            .to_luma8();
        assert_eq!(bits.get_pixel(0, 0).0[0], 255);
        assert_eq!(bits.get_pixel(1, 0).0[0], 0);
        assert!(pixels(&[0; 5], 2, 2, 8).is_err());
        assert!(pixels(&[], 0, 0, 8).is_err());
    }

    // ------------------------------------------------------------- OCR first

    use crate::ingest::OcrPolicy;
    use crate::ocr::{OcrPage, PageOcr};
    use std::sync::Mutex;

    /// An OCR engine that answers from a script, keyed by the picture's width,
    /// so each page of a test PDF can have its own reading.
    struct FakeOcr {
        by_width: Vec<(u32, Result<OcrPage, String>)>,
        seen: Mutex<Vec<u32>>,
    }

    impl PageOcr for FakeOcr {
        fn read(&self, img: &DynamicImage) -> Result<OcrPage, String> {
            self.seen.lock().unwrap().push(img.width());
            self.by_width
                .iter()
                .find(|(w, _)| *w == img.width())
                .map(|(_, r)| r.clone())
                .unwrap_or_else(|| Err("no script".into()))
        }
    }

    fn page_of(text: &str, conf: f32, low: f32, ink: f32) -> OcrPage {
        OcrPage {
            text: text.into(),
            words: text.split_whitespace().count(),
            mean_confidence: conf,
            low_share: low,
            ink,
        }
    }

    const GOOD: &str = "La mitocondria produce la mayor parte del ATP de la celula.";

    fn with<R>(
        ocr: &FakeOcr,
        llm: Option<&FakeLlm>,
        vision_pages: usize,
        f: impl FnOnce(&Readers) -> R,
    ) -> R {
        let policy = OcrPolicy {
            vision_pages,
            workers: 4,
            ..OcrPolicy::default()
        };
        let readers = Readers::new(llm.map(|l| l as &dyn Llm), Some(ocr), policy);
        f(&readers)
    }

    #[test]
    fn confident_pages_are_read_by_ocr_alone() {
        let pdf = build_pdf(&[("", scan(40, 60)), ("", scan(50, 60))], 0);
        let ocr = FakeOcr {
            by_width: vec![
                (40, Ok(page_of(GOOD, 92.0, 0.0, 0.1))),
                (
                    50,
                    Ok(page_of(
                        &GOOD.replace("mitocondria", "celula"),
                        90.0,
                        0.0,
                        0.1,
                    )),
                ),
            ],
            seen: Mutex::default(),
        };
        let llm = FakeLlm::ok([]);
        let got = with(&ocr, Some(&llm), 4, |r| read("s.pdf", &pdf, r)).unwrap();
        assert!(got.text.contains("mitocondria") && got.text.contains("celula"));
        assert!(
            !got.from_image,
            "no model wrote anything, so there is nothing to review"
        );
        assert!(got.warning.is_none(), "{:?}", got.warning);
        assert!(
            llm.seen.lock().unwrap().is_empty(),
            "the model was never asked"
        );
    }

    #[test]
    fn an_unsure_page_goes_to_the_vision_model_and_the_rest_stay_with_ocr() {
        let pdf = build_pdf(&[("", scan(40, 60)), ("", scan(50, 60))], 0);
        let ocr = FakeOcr {
            by_width: vec![
                (40, Ok(page_of(GOOD, 92.0, 0.0, 0.1))),
                (50, Ok(page_of("xx", 20.0, 0.9, 0.3))),
            ],
            seen: Mutex::default(),
        };
        let llm = FakeLlm::ok(["Un diagrama de una celula con sus partes."]);
        let got = with(&ocr, Some(&llm), 4, |r| read("s.pdf", &pdf, r)).unwrap();
        assert!(got.text.contains("mitocondria"));
        assert!(got.text.contains("diagrama"), "{}", got.text);
        assert!(
            got.from_image,
            "the model wrote a page, so it is flagged for review"
        );
        assert_eq!(
            llm.seen.lock().unwrap().len(),
            1,
            "one call, for the unsure page only"
        );
        assert!(
            got.text.find("mitocondria").unwrap() < got.text.find("diagrama").unwrap(),
            "order kept"
        );
    }

    #[test]
    fn the_vision_budget_is_spent_on_the_least_confident_pages() {
        let pdf = build_pdf(
            &[("", scan(40, 60)), ("", scan(50, 60)), ("", scan(60, 60))],
            0,
        );
        let ocr = FakeOcr {
            by_width: vec![
                (40, Ok(page_of("worst page text here ok", 30.0, 0.5, 0.2))),
                (
                    50,
                    Ok(page_of("middling page text here ok", 55.0, 0.3, 0.2)),
                ),
                (
                    60,
                    Ok(page_of("better page text here okay", 65.0, 0.1, 0.2)),
                ),
            ],
            seen: Mutex::default(),
        };
        let llm = FakeLlm::ok(["From the model about the worst page."]);
        let got = with(&ocr, Some(&llm), 1, |r| read("s.pdf", &pdf, r)).unwrap();
        assert_eq!(llm.seen.lock().unwrap().len(), 1);
        assert!(got.text.contains("worst page"), "{}", got.text);
        assert!(got.text.contains("middling page text") && got.text.contains("better page text"));
        let w = got.warning.unwrap();
        assert!(
            w.contains("pages 2, 3"),
            "the doubtful pages are listed: {w}"
        );
    }

    #[test]
    fn without_a_vision_model_unsure_pages_keep_their_ocr_text_with_a_warning() {
        let pdf = build_pdf(&[("", scan(40, 60))], 0);
        let ocr = FakeOcr {
            by_width: vec![(
                40,
                Ok(page_of("garbled but present text here", 40.0, 0.5, 0.2)),
            )],
            seen: Mutex::default(),
        };
        let got = with(&ocr, None, 4, |r| read("s.pdf", &pdf, r)).unwrap();
        assert!(got.text.contains("garbled"));
        assert!(!got.from_image);
        assert!(got.warning.unwrap().contains("Model for images"));
    }

    #[test]
    fn a_blank_page_is_skipped_without_a_model_call() {
        let pdf = build_pdf(&[("", scan(40, 60)), ("", scan(50, 60))], 0);
        let ocr = FakeOcr {
            by_width: vec![
                (40, Ok(page_of(GOOD, 92.0, 0.0, 0.1))),
                (50, Ok(page_of("", 0.0, 0.0, 0.0))),
            ],
            seen: Mutex::default(),
        };
        let llm = FakeLlm::ok([]);
        let got = with(&ocr, Some(&llm), 4, |r| read("s.pdf", &pdf, r)).unwrap();
        assert!(got.text.contains("mitocondria"));
        assert!(llm.seen.lock().unwrap().is_empty());
        assert!(got.warning.is_none());
    }

    #[test]
    fn when_the_engine_fails_on_a_page_the_vision_model_reads_it() {
        let pdf = build_pdf(&[("", scan(40, 60))], 0);
        let ocr = FakeOcr {
            by_width: vec![(40, Err("boom".into()))],
            seen: Mutex::default(),
        };
        let llm = FakeLlm::ok(["Texto leido por el modelo."]);
        let got = with(&ocr, Some(&llm), 4, |r| read("s.pdf", &pdf, r)).unwrap();
        assert!(got.text.contains("leido por el modelo") && got.from_image);
    }

    #[test]
    fn pages_are_ocred_in_parallel() {
        let pdf = build_pdf(&(0..6).map(|_| ("", scan(40, 60))).collect::<Vec<_>>(), 0);
        struct Slow(
            std::sync::atomic::AtomicUsize,
            std::sync::atomic::AtomicUsize,
        );
        impl PageOcr for Slow {
            fn read(&self, _: &DynamicImage) -> Result<OcrPage, String> {
                use std::sync::atomic::Ordering::SeqCst;
                let n = self.0.fetch_add(1, SeqCst) + 1;
                self.1.fetch_max(n, SeqCst);
                std::thread::sleep(std::time::Duration::from_millis(50));
                self.0.fetch_sub(1, SeqCst);
                Ok(page_of(GOOD, 90.0, 0.0, 0.1))
            }
        }
        let slow = Slow(Default::default(), Default::default());
        let policy = OcrPolicy {
            workers: 4,
            ..OcrPolicy::default()
        };
        let readers = Readers::new(None, Some(&slow), policy);
        let started = std::time::Instant::now();
        let got = read("p.pdf", &pdf, &readers).unwrap();
        assert!(
            started.elapsed() < std::time::Duration::from_millis(250),
            "{:?}",
            started.elapsed()
        );
        assert!(slow.1.load(std::sync::atomic::Ordering::SeqCst) > 1);
        assert_eq!(got.text.matches("mitocondria").count(), 6);
    }

    #[test]
    fn a_garbled_pdf_is_an_error_not_a_crash() {
        let llm = FakeLlm::ok([]);
        assert!(read(
            "x.pdf",
            b"%PDF-1.4 garbage",
            &Readers::vision_only(Some(&llm))
        )
        .is_err());
        let _ = (Message::user("x"), std::io::sink().write(b""));
    }
}
