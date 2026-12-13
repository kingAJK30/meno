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
    let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64).unwrap();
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
    let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64).unwrap();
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
    let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64).unwrap();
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
            // Wait for a second page to be in flight. If pages were read one at a
            // time this never happens (and the wait ends after two seconds), so
            // the test proves parallelism without depending on how fast the
            // machine is.
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while self.1.load(SeqCst) < 2 && std::time::Instant::now() < deadline {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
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
    let got = read("p.pdf", &pdf, &readers).unwrap();
    let peak = slow.1.load(std::sync::atomic::Ordering::SeqCst);
    assert!(peak > 1, "pages were read one at a time");
    assert!(peak <= 4, "but never more than the workers allowed: {peak}");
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

// ------------------------------------------------ pictures that lie about their size

#[test]
fn a_stream_built_to_explode_is_stopped_without_unpacking_it() {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    // 64 MB of zeros squeeze to about 64 KB.
    let zeros = vec![0u8; 1 << 20];
    for _ in 0..64 {
        z.write_all(&zeros).unwrap();
    }
    let bomb = z.finish().unwrap();
    assert!(bomb.len() < 200_000, "it really is small: {}", bomb.len());
    assert!(
        inflates_beyond(&bomb, 1 << 20),
        "1 MB is far less than it unpacks to"
    );
    assert!(!inflates_beyond(&bomb, 70 << 20), "but it fits in 70 MB");
}

#[test]
fn an_ordinary_picture_stream_and_a_broken_one_are_not_too_big() {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    z.write_all(&[7u8; 300]).unwrap();
    let small = z.finish().unwrap();
    assert!(!inflates_beyond(&small, 1000));
    assert!(
        !inflates_beyond(b"not a zlib stream at all", 10),
        "a broken stream is for the real decoder to report"
    );
}
