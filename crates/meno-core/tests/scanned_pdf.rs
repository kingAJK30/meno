//! Reading the scanned example textbook with the real Tesseract: the words
//! that ruled blanks and accents used to break come out right, and it is fast.
//! Skipped when Tesseract or its Spanish data is not installed.

use meno_core::config::Config;
use meno_core::ingest::{self, NoteSource, ReaderKit};

#[test]
fn the_scanned_spanish_textbook_reads_quickly_and_well() {
    let mut cfg = Config::default();
    cfg.ocr.languages = "spa,eng".into(); // a comma, as people write it
    if meno_core::ocr::Tesseract::detect(&cfg.ocr).is_err() {
        eprintln!("skipped: no tesseract with spa and eng");
        return;
    }
    let pdf = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/notes/spanish_textbook.pdf");
    let kit = ReaderKit::new(&cfg, None);
    let started = std::time::Instant::now();
    let got = ingest::extract_all(&[NoteSource::Path(pdf)], &kit.readers());
    let took = started.elapsed();
    let note = got[0].as_ref().expect("the textbook reads");
    let text = &note.text;
    assert!(
        !note.from_image && note.warning.is_none(),
        "{:?}",
        note.warning
    );
    // All 22 pages.
    for page in 235..=256 {
        assert!(text.contains(&page.to_string()), "page {page} missing");
    }
    // Words beside a blank to write on are not glued to it or to each other.
    for words in [
        "la ventana",
        "a mi amigo, y lo",
        "con un hombre elegante",
        "en el lavaplatos",
        "una fiesta ayer",
    ] {
        assert!(text.contains(words), "{words:?} missing");
    }
    for glued in ["laventana", "amiamigo", "conun", "enellavaplatos"] {
        assert!(!text.contains(glued), "{glued:?} found");
    }
    // Accents.
    for word in [
        "televisión",
        "niño",
        "película",
        "prefirió",
        "-ió",
        "diálogo",
        "cuestión",
    ] {
        assert!(text.contains(word), "{word:?} missing");
    }
    // Table rows stay together, so a word keeps its translation.
    assert!(text.contains("anteayer the day before yesterday"), "{text}");
    // Against a transcription checked by hand, page by page, nearly every word
    // is found, accents and case included. 99.4% when this was written.
    let truth = include_str!("data/spanish_textbook.txt");
    let (recall, missing) = recall(truth, text);
    eprintln!(
        "word recall {recall:.4}, {} missing, read in {took:?}",
        missing.len()
    );
    assert!(
        recall >= 0.99,
        "word recall {recall:.4}; missing: {missing:?}"
    );
    // Generous for a loaded CI machine; about a second on a 12-core desktop.
    assert!(took.as_secs_f64() < 20.0, "took {took:?}");
}

/// The words of a text: whitespace-separated, surrounding punctuation
/// stripped, alternatives ("decir/decir") split, and tokens with no letter
/// or digit (blanks, rules, bullets) dropped.
fn words(text: &str) -> Vec<String> {
    const PUNCT: &[char] = &[
        '.', ',', ';', ':', '(', ')', '[', ']', '{', '}', '"', '\'', '¿', '?', '¡', '!', '“', '”',
        '‘', '’', '«', '»', '•', '*', '—', '–', '_', '~', '|', '<', '>',
    ];
    text.replace(['’', '‘'], "'")
        .replace('ﬁ', "fi")
        .replace('ﬂ', "fl")
        .split_whitespace()
        .flat_map(|t| t.split('/'))
        .map(|t| t.trim_matches(PUNCT).to_string())
        .filter(|t| t.chars().any(char::is_alphanumeric))
        .collect()
}

/// The share of the truth's words found in the text, counted with
/// multiplicity but in any order (a two-column table may be read either way),
/// and the words not found.
fn recall(truth: &str, text: &str) -> (f64, Vec<String>) {
    let mut have: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for w in words(text) {
        *have.entry(w).or_default() += 1;
    }
    let truth = words(truth);
    let mut missing = Vec::new();
    for w in &truth {
        match have.get_mut(w) {
            Some(n) if *n > 0 => *n -= 1,
            _ => missing.push(w.clone()),
        }
    }
    (1.0 - missing.len() as f64 / truth.len() as f64, missing)
}
