use super::extractors::{decode_entities, zip_archive, zip_entry_text};
use super::*;
use crate::llm::FakeLlm;
use std::io::Write;

fn png(w: u32, h: u32) -> Vec<u8> {
    super::test_support::encode(w, h, image::ImageFormat::Png)
}

fn jpeg(w: u32, h: u32) -> Vec<u8> {
    super::test_support::encode(w, h, image::ImageFormat::Jpeg)
}

fn zip_of(files: &[(&str, &str)]) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, body) in files {
        w.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        w.write_all(body.as_bytes()).unwrap();
    }
    w.finish().unwrap().into_inner()
}

#[test]
fn plain_text_and_markdown_pass_through_tidied() {
    let e = extract("n.md", b"# Title\r\n\r\n\r\n\r\nSome  text.   \n", None).unwrap();
    assert_eq!(e.text, "# Title\n\nSome  text.");
    assert!(!e.from_image);
}

#[test]
fn html_loses_tags_scripts_and_entities() {
    let html = "<html><head><style>p{}</style><script>var a='<b>';</script></head>\
        <body><h1>Cells &amp; tissues</h1><p>One<br>two &lt;3 &#233; &#x41;</p>\
        <!-- hidden --><p>Three</p></body></html>";
    let t = tidy(&html_to_text(html));
    assert_eq!(t, "Cells & tissues\n\nOne\ntwo <3 é A\n\nThree");
}

#[test]
fn an_unknown_entity_is_left_alone() {
    assert_eq!(decode_entities("a &foo; b & c"), "a &foo; b & c");
}

#[test]
fn docx_paragraphs_become_lines() {
    let xml = r#"<w:document><w:body><w:p><w:r><w:t>First</w:t></w:r><w:r><w:t xml:space="preserve"> line</w:t></w:r></w:p><w:p><w:r><w:t>Second &amp; last</w:t></w:r></w:p></w:body></w:document>"#;
    let bytes = zip_of(&[("word/document.xml", xml)]);
    let e = extract("a.docx", &bytes, None).unwrap();
    assert_eq!(e.text, "First line\nSecond & last");
}

#[test]
fn epub_chapters_are_joined_in_name_order() {
    let bytes = zip_of(&[
        ("OEBPS/ch2.xhtml", "<html><body><p>Two</p></body></html>"),
        ("OEBPS/ch1.xhtml", "<html><body><p>One</p></body></html>"),
        ("mimetype", "application/epub+zip"),
    ]);
    let e = extract("b.epub", &bytes, None).unwrap();
    assert_eq!(e.text, "One\n\nTwo");
}

#[test]
fn a_broken_archive_is_a_readable_error_not_a_panic() {
    assert!(matches!(
        extract("a.docx", b"not a zip", None),
        Err(IngestError::Unreadable { .. })
    ));
    assert!(matches!(
        extract("a.pdf", b"not a pdf", None),
        Err(IngestError::Unreadable { .. })
    ));
}

#[test]
fn empty_and_unsupported_files_are_refused_with_clear_errors() {
    assert!(matches!(
        extract("e.txt", b"  \n\n ", None),
        Err(IngestError::NoText(_))
    ));
    assert!(matches!(
        extract("a.exe", b"x", None),
        Err(IngestError::Unsupported(_))
    ));
}

#[test]
fn an_image_needs_a_vision_model_and_sends_the_picture() {
    assert!(matches!(
        extract("p.png", &png(2, 2), None),
        Err(IngestError::NoVisionModel(_))
    ));
    let llm = FakeLlm::ok(["Mitochondria make ATP."]);
    let e = extract("p.PNG", &png(2, 2), Some(&llm)).unwrap();
    assert_eq!(e.text, "Mitochondria make ATP.");
    assert!(e.from_image);
    let seen = llm.seen.lock().unwrap();
    let sent = &seen[0][1];
    assert_eq!(sent.images.len(), 1);
    assert!(sent.images[0].starts_with("data:image/png;base64,"));
}

#[test]
fn a_vision_failure_names_the_file() {
    let llm = FakeLlm::new([Err(LlmError::Unreachable("down".into()))]);
    let err = extract("p.jpg", &jpeg(2, 2), Some(&llm)).unwrap_err();
    assert!(err
        .to_string()
        .starts_with("p.jpg: your image model failed"));
}

#[test]
fn chunks_break_between_paragraphs_near_the_target_size() {
    let para = "word ".repeat(100); // 500 chars
    let text = [para.trim(); 7].join("\n\n");
    let chunks = chunk(&text);
    assert!(chunks.len() >= 2, "{} chunks", chunks.len());
    assert!(chunks
        .iter()
        .all(|c| c.chars().count() <= CHUNK_TARGET + 500));
    let joined = chunks.join("\n\n");
    assert_eq!(joined.matches("word").count(), 700, "nothing lost");
}

#[test]
fn a_huge_paragraph_is_cut_at_sentences() {
    let text = "This is a sentence. ".repeat(500);
    let chunks = chunk(&text);
    assert!(chunks.len() > 2);
    assert!(chunks
        .iter()
        .all(|c| c.chars().count() <= CHUNK_TARGET * 2 && c.ends_with('.')));
}

#[test]
fn short_and_empty_text_chunk_sensibly() {
    assert_eq!(chunk("just this"), vec!["just this"]);
    assert!(chunk("").is_empty());
    assert!(chunk(" \n\n ").is_empty());
}

#[test]
fn chunking_handles_multibyte_text() {
    let text = "é".repeat(5000);
    let chunks = chunk(&text);
    assert_eq!(
        chunks.iter().map(|c| c.chars().count()).sum::<usize>(),
        5000
    );
}

#[test]
fn directories_are_walked_and_unsupported_files_reported() {
    let dir = std::env::temp_dir().join(format!("meno-gather-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("a.md"), "a").unwrap();
    std::fs::write(dir.join("sub/b.txt"), "b").unwrap();
    std::fs::write(dir.join("sub/c.bin"), "c").unwrap();
    std::fs::write(dir.join(".hidden.md"), "h").unwrap();
    let g = gather(std::slice::from_ref(&dir)).unwrap();
    let names = |v: &[PathBuf]| -> Vec<String> {
        v.iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    };
    assert_eq!(names(&g.files), vec!["a.md", "b.txt"]);
    assert_eq!(names(&g.skipped), vec!["c.bin"]);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn adding_a_note_stores_text_and_chunks() {
    let mut s = Store::open_in_memory().unwrap();
    let d = s.import_deck(&Default::default()).unwrap();
    let e = extract("n.txt", b"hello there", None).unwrap();
    add_note(&mut s, d, &e).unwrap();
    let notes = s.notes(d).unwrap();
    assert_eq!((notes[0].filename.as_str(), notes[0].chunks), ("n.txt", 1));
}

// ------------------------------------------------------- files that lie about their size

fn zip_with(name: &str, body: &[u8]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    z.start_file(name, zip::write::SimpleFileOptions::default())
        .unwrap();
    z.write_all(body).unwrap();
    z.finish().unwrap().into_inner()
}

#[test]
fn an_entry_that_unpacks_past_the_budget_is_refused_not_unpacked() {
    // 1 MB of zeros squeezes to a kilobyte or so.
    let bytes = zip_with("a.txt", &vec![b'x'; 1 << 20]);
    assert!(bytes.len() < 10_000, "a small file: {}", bytes.len());
    let mut zip = zip_archive(&bytes).unwrap();
    let mut budget = 4096;
    let err = zip_entry_text(&mut zip, "a.txt", &mut budget).unwrap_err();
    assert!(err.contains("far more text"), "{err}");
    let mut roomy = 2 << 20;
    let text = zip_entry_text(&mut zip, "a.txt", &mut roomy).unwrap();
    assert_eq!(text.len(), 1 << 20);
    assert_eq!(roomy, (2 << 20) - (1 << 20), "what was read is spent");
}

#[test]
fn the_budget_is_shared_by_every_entry_of_a_file() {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for name in ["1.xhtml", "2.xhtml", "3.xhtml"] {
        z.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(&[b'a'; 400]).unwrap();
    }
    let bytes = z.finish().unwrap().into_inner();
    let mut zip = zip_archive(&bytes).unwrap();
    let mut budget = 1000;
    assert!(zip_entry_text(&mut zip, "1.xhtml", &mut budget).is_ok());
    assert!(zip_entry_text(&mut zip, "2.xhtml", &mut budget).is_ok());
    assert!(
        zip_entry_text(&mut zip, "3.xhtml", &mut budget).is_err(),
        "three chapters of 400 do not fit in 1000 together"
    );
}

#[test]
fn a_picture_claiming_a_huge_canvas_is_refused_by_its_size() {
    assert!(too_many_pixels(20_000, 20_000, MAX_IMAGE_PIXELS));
    assert!(
        !too_many_pixels(6_000, 8_000, MAX_IMAGE_PIXELS),
        "a big scan is fine"
    );
    assert!(!too_many_pixels(u32::MAX, 0, MAX_IMAGE_PIXELS));
    assert!(
        too_many_pixels(u32::MAX, u32::MAX, MAX_IMAGE_PIXELS),
        "the product cannot overflow"
    );
}
