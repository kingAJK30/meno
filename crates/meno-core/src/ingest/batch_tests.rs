use super::*;
use crate::llm::FakeLlm;

fn bytes(name: &str, body: &[u8]) -> NoteSource {
    NoteSource::Bytes {
        filename: name.into(),
        bytes: body.to_vec(),
    }
}

#[test]
fn a_batch_stores_text_holds_images_and_reports_failures() {
    let mut s = Store::open_in_memory().unwrap();
    let d = s.import_deck(&Default::default()).unwrap();
    let vision = FakeLlm::ok(["Text from the picture."]);
    let batch = extract_all(
        &[
            bytes("a.md", b"alpha"),
            bytes(
                "b.png",
                &test_support::encode(4, 4, image::ImageFormat::Png),
            ),
            bytes("c.exe", b"x"),
            bytes("d.txt", b"  "),
        ],
        &Readers::vision_only(Some(&vision)),
    );
    let added = store_batch(&mut s, d, batch);
    assert_eq!(added.stored, vec!["a.md"]);
    assert_eq!(added.to_confirm.len(), 1);
    assert_eq!(added.to_confirm[0].text, "Text from the picture.");
    assert_eq!(added.failed.len(), 2);
    assert_eq!(
        s.notes(d).unwrap().len(),
        1,
        "the image is not saved until confirmed"
    );
    add_note(&mut s, d, &added.to_confirm[0]).unwrap();
    assert_eq!(s.notes(d).unwrap().len(), 2);
}

#[test]
fn a_pdf_read_by_a_model_goes_into_the_notes_not_the_review_queue() {
    let mut s = Store::open_in_memory().unwrap();
    let d = s.import_deck(&Default::default()).unwrap();
    let batch = vec![Ok(Extracted {
        filename: "scan.pdf".into(),
        text: "Read from the pages.".into(),
        from_image: true,
        warning: Some("read by an image model".into()),
    })];
    let added = store_batch(&mut s, d, batch);
    assert_eq!(added.stored, vec!["scan.pdf"]);
    assert!(added.to_confirm.is_empty());
    assert_eq!(added.warnings.len(), 1);
    assert_eq!(s.notes(d).unwrap().len(), 1);
}
