use super::test_support::encode;
use super::*;
use crate::llm::FakeLlm;
use image::ImageFormat;

fn dims(bytes: &[u8]) -> (u32, u32) {
    image::load_from_memory(bytes)
        .unwrap()
        .into_rgb8()
        .dimensions()
}

#[test]
fn a_small_upright_image_is_sent_exactly_as_it_is() {
    let png = encode(300, 200, ImageFormat::Png);
    let (mime, sent) = prepare_image("image/png", &png).unwrap();
    assert_eq!((mime, sent), ("image/png", png));
}

#[test]
fn a_large_image_is_shrunk_to_the_limit_keeping_its_shape_and_format() {
    let big = encode(MAX_IMAGE_SIDE * 2, MAX_IMAGE_SIDE, ImageFormat::Png);
    let (mime, sent) = prepare_image("image/png", &big).unwrap();
    assert_eq!(mime, "image/png");
    assert_eq!(dims(&sent), (MAX_IMAGE_SIDE, MAX_IMAGE_SIDE / 2));
    assert!(sent.len() < big.len(), "{} < {}", sent.len(), big.len());

    let tall = encode(900, 3600, ImageFormat::Jpeg);
    let (mime, sent) = prepare_image("image/jpeg", &tall).unwrap();
    assert_eq!(mime, "image/jpeg");
    assert_eq!(dims(&sent), (MAX_IMAGE_SIDE / 4, MAX_IMAGE_SIDE));
}

#[test]
fn what_the_model_receives_is_the_shrunk_picture() {
    let llm = FakeLlm::ok(["text"]);
    let big = encode(MAX_IMAGE_SIDE + 200, 100, ImageFormat::Png);
    extract("wide.png", &big, Some(&llm)).unwrap();
    let sent = llm.seen.lock().unwrap()[0][1].images[0].clone();
    let b64 = sent.strip_prefix("data:image/png;base64,").unwrap();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .unwrap();
    assert_eq!(dims(&bytes).0, MAX_IMAGE_SIDE);
}

#[test]
fn something_that_is_not_an_image_is_refused_before_the_model_is_asked() {
    let llm = FakeLlm::ok(["never used"]);
    let err = extract("fake.png", b"not an image", Some(&llm)).unwrap_err();
    assert!(matches!(err, IngestError::Unreadable { .. }), "{err}");
    assert!(err.to_string().contains("could not be read"));
    assert!(
        llm.seen.lock().unwrap().is_empty(),
        "no model call was wasted"
    );
}

#[test]
fn a_batch_is_read_in_parallel_and_keeps_its_order() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    /// A slow model that records how many calls overlap.
    struct Slow {
        now: AtomicUsize,
        peak: AtomicUsize,
    }
    impl Llm for Slow {
        fn complete(&self, m: &[Message]) -> std::result::Result<String, LlmError> {
            let n = self.now.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak.fetch_max(n, Ordering::SeqCst);
            // Wait for a second call to be in flight; read one at a time, that
            // never happens (the wait ends after two seconds). This proves the
            // overlap without depending on how fast the machine is.
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while self.peak.load(Ordering::SeqCst) < 2 && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(2));
            }
            self.now.fetch_sub(1, Ordering::SeqCst);
            Ok(format!("picture {}", m[1].images[0].len()))
        }
    }
    let slow = Arc::new(Slow {
        now: AtomicUsize::new(0),
        peak: AtomicUsize::new(0),
    });
    // Different sizes give each picture a different reply.
    let sources: Vec<NoteSource> = (1..=6)
        .map(|i| NoteSource::Bytes {
            filename: format!("p{i}.png"),
            bytes: encode(10 * i, 10, ImageFormat::Png),
        })
        .collect();
    let readers = Readers::new(
        Some(slow.as_ref()),
        None,
        OcrPolicy {
            vision_slots: 3,
            ..OcrPolicy::default()
        },
    );
    let got = extract_all(&sources, &readers);
    assert!(slow.peak.load(Ordering::SeqCst) > 1, "calls overlapped");
    assert!(
        slow.peak.load(Ordering::SeqCst) <= 3,
        "but never too many at once"
    );
    let names: Vec<_> = got
        .iter()
        .map(|r| r.as_ref().unwrap().filename.clone())
        .collect();
    assert_eq!(
        names,
        ["p1.png", "p2.png", "p3.png", "p4.png", "p5.png", "p6.png"]
    );
    let texts: Vec<_> = got
        .iter()
        .map(|r| r.as_ref().unwrap().text.clone())
        .collect();
    let mut sorted = texts.clone();
    sorted.sort_by_key(|t| t.len());
    assert_eq!(texts.len(), 6);
    assert_eq!(
        texts.iter().collect::<std::collections::HashSet<_>>().len(),
        6,
        "each picture got its own reply"
    );
}

#[test]
fn one_bad_file_does_not_stop_the_others() {
    let llm = FakeLlm::ok(["fine"]);
    let sources = vec![
        NoteSource::Bytes {
            filename: "a.md".into(),
            bytes: b"alpha".to_vec(),
        },
        NoteSource::Bytes {
            filename: "b.png".into(),
            bytes: b"junk".to_vec(),
        },
        NoteSource::Bytes {
            filename: "c.txt".into(),
            bytes: b"gamma".to_vec(),
        },
    ];
    let got = extract_all(&sources, &Readers::vision_only(Some(&llm)));
    assert!(got[0].is_ok() && got[1].is_err() && got[2].is_ok());
}
