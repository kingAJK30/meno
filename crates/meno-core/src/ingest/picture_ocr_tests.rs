use super::*;
use crate::llm::FakeLlm;
use crate::ocr::{OcrPage, PageOcr};

struct Says(std::result::Result<OcrPage, String>);
impl PageOcr for Says {
    fn read(&self, _: &image::DynamicImage) -> std::result::Result<OcrPage, String> {
        self.0.clone()
    }
}

fn page(text: &str, conf: f32, ink: f32) -> OcrPage {
    OcrPage {
        text: text.into(),
        words: text.split_whitespace().count(),
        mean_confidence: conf,
        low_share: 0.0,
        ink,
    }
}

fn png() -> Vec<u8> {
    test_support::encode(20, 20, image::ImageFormat::Png)
}

const TEXT: &str = "Mitochondria make most of the cell's ATP.";

fn read(ocr: &Says, llm: Option<&FakeLlm>) -> Result<Extracted> {
    let readers = Readers::new(llm.map(|l| l as &dyn Llm), Some(ocr), OcrPolicy::default());
    extract_with("p.png", &png(), &readers)
}

#[test]
fn a_picture_ocr_reads_well_never_reaches_the_model() {
    let llm = FakeLlm::ok([]);
    let got = read(&Says(Ok(page(TEXT, 95.0, 0.1))), Some(&llm)).unwrap();
    assert_eq!(got.text, TEXT);
    assert!(!got.from_image, "OCR text is not reviewed");
    assert!(llm.seen.lock().unwrap().is_empty());
}

#[test]
fn a_picture_ocr_cannot_read_goes_to_the_model_and_is_reviewed() {
    let llm = FakeLlm::ok(["A diagram of a cell."]);
    let got = read(&Says(Ok(page("", 0.0, 0.4))), Some(&llm)).unwrap();
    assert_eq!(got.text, "A diagram of a cell.");
    assert!(got.from_image);
}

#[test]
fn without_a_model_a_poor_reading_is_kept_with_a_warning_and_an_empty_one_is_an_error() {
    let weak = read(&Says(Ok(page(TEXT, 40.0, 0.1))), None).unwrap();
    assert_eq!(weak.text, TEXT);
    assert!(weak.warning.unwrap().contains("Model for images"));
    assert!(matches!(
        read(&Says(Ok(page("", 0.0, 0.4))), None),
        Err(IngestError::NoVisionModel(_))
    ));
    assert!(matches!(
        read(&Says(Ok(page("", 0.0, 0.0))), None),
        Err(IngestError::NoText(_))
    ));
}

#[test]
fn a_failing_engine_falls_back_to_the_model() {
    let llm = FakeLlm::ok(["From the model."]);
    let got = read(&Says(Err("crashed".into())), Some(&llm)).unwrap();
    assert_eq!(got.text, "From the model.");
    assert!(got.warning.unwrap().contains("Text recognition failed"));
    assert!(read(&Says(Err("crashed".into())), None).is_err());
}
