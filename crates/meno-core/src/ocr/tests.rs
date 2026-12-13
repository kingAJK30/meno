use super::*;

fn page(text: &str, conf: f32, low: f32, ink: f32) -> OcrPage {
    OcrPage {
        text: text.into(),
        words: text.split_whitespace().count(),
        mean_confidence: conf,
        low_share: low,
        ink,
    }
}

const LONG: &str = "Mitochondria make most of the cell's ATP.";

#[test]
fn a_clear_reading_is_kept() {
    assert!(matches!(
        classify(page(LONG, 90.0, 0.02, 0.05), 70.0),
        Verdict::Confident(_)
    ));
}

#[test]
fn a_page_with_nothing_on_it_is_blank_not_unsure() {
    assert_eq!(classify(page("", 0.0, 0.0, 0.0), 70.0), Verdict::Blank);
}

#[test]
fn little_text_on_a_page_full_of_ink_is_a_picture() {
    assert!(matches!(
        classify(page("Fig 1", 88.0, 0.0, 0.3), 70.0),
        Verdict::Unsure(_)
    ));
}

#[test]
fn low_average_or_many_doubtful_words_make_a_page_unsure() {
    assert!(matches!(
        classify(page(LONG, 55.0, 0.1, 0.05), 70.0),
        Verdict::Unsure(_)
    ));
    // A healthy average can hide a bad region.
    assert!(matches!(
        classify(page(LONG, 85.0, 0.4, 0.05), 70.0),
        Verdict::Unsure(_)
    ));
    // The threshold is the caller's.
    assert!(matches!(
        classify(page(LONG, 55.0, 0.1, 0.05), 50.0),
        Verdict::Confident(_)
    ));
}

const TSV: &str = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
1\t1\t0\t0\t0\t0\t0\t0\t100\t100\t-1\t\n\
5\t1\t1\t1\t1\t1\t0\t0\t10\t10\t96.5\tHola\n\
5\t1\t1\t1\t1\t2\t0\t0\t10\t10\t92\tmundo\n\
5\t1\t1\t1\t2\t1\t0\t0\t10\t10\t88\tsegunda\n\
5\t1\t1\t2\t1\t1\t0\t0\t10\t10\t40\tOtro\n\
5\t1\t1\t2\t1\t2\t0\t0\t10\t10\t-1\t\n\
5\t1\t2\t1\t1\t1\t0\t0\t10\t10\t90\tfin\n";

#[test]
fn tsv_becomes_lines_paragraphs_and_confidence() {
    let p = parse_tsv(TSV, 0.1);
    assert_eq!(p.text, "Hola mundo\nsegunda\n\nOtro\n\nfin");
    assert_eq!(p.words, 5);
    assert!((p.mean_confidence - (96.5 + 92.0 + 88.0 + 40.0 + 90.0) / 5.0).abs() < 0.01);
    assert!((p.low_share - 0.2).abs() < 1e-6);
    assert_eq!(p.ink, 0.1);
}

#[test]
fn language_codes_keep_order_and_drop_repeats_and_empty_stays_empty() {
    assert_eq!(language_codes("eng,spa"), ["eng", "spa"]);
    assert_eq!(language_codes("spa+eng+spa"), ["spa", "eng"]);
    assert!(language_codes("").is_empty(), "no language chosen");
    assert!(language_codes(" , + ").is_empty());
}

#[test]
fn english_is_joined_last_and_the_others_keep_their_order() {
    let j =
        |codes: &[&str]| join_languages(&codes.iter().map(|c| c.to_string()).collect::<Vec<_>>());
    assert_eq!(j(&["eng", "spa"]), "spa+eng");
    assert_eq!(j(&["eng"]), "eng");
    assert_eq!(j(&["fra", "eng", "deu"]), "fra+deu+eng");
    assert_eq!(j(&["spa"]), "spa");
    assert_eq!(j(&[]), "");
}

#[test]
fn languages_have_names_and_unknown_codes_show_as_they_are() {
    assert_eq!(language_name("spa"), "Spanish");
    assert_eq!(language_name("chi_sim"), "Chinese (Simplified)");
    assert_eq!(language_name("qqq"), "qqq");
    assert!(is_language("spa") && is_language("chi_sim"));
    assert!(!is_language("osd") && !is_language("equ") && !is_language("script/Latin"));
    // Every name is for a distinct code.
    let mut seen = std::collections::HashSet::new();
    assert!(LANGUAGE_NAMES.iter().all(|(c, _)| seen.insert(*c)));
}

#[cfg(unix)]
#[test]
fn the_installed_languages_are_read_from_the_program() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("meno-fake-tess-list-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("tesseract");
    // Older versions print the list on stderr.
    std::fs::write(
        &script,
        "#!/bin/sh\necho 'List of available languages (3):' >&2\necho eng >&2\necho osd >&2\necho spa >&2\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let cmd = script.to_string_lossy().to_string();
    assert_eq!(list_languages(&cmd).unwrap(), ["eng", "osd", "spa"]);
    let choices = language_choices(&cmd, "eng+fra").unwrap();
    let shown: Vec<_> = choices
        .iter()
        .map(|l| (l.code.as_str(), l.on, l.missing))
        .collect();
    assert_eq!(
        shown,
        [
            ("eng", true, false),
            ("spa", false, false),
            ("fra", true, true)
        ],
        "installed ones by name, then a chosen one that is missing"
    );
    assert!(list_languages("").unwrap_err().contains("turned off"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn languages_may_be_written_with_commas_or_spaces() {
    assert_eq!(language_list("eng+spa"), "eng+spa");
    assert_eq!(language_list("eng,spa"), "eng+spa");
    assert_eq!(language_list(" eng, spa ;fra "), "eng+spa+fra");
    assert_eq!(language_list("eng spa"), "eng+spa");
    assert_eq!(language_list(""), "eng");
    assert_eq!(language_list(" , "), "eng");
}

#[cfg(unix)]
#[test]
fn a_comma_separated_language_list_is_checked_code_by_code() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("meno-fake-tess-comma-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("tesseract");
    std::fs::write(
        &script,
        "#!/bin/sh\necho 'List of languages (2):'\necho eng\necho spa\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let cfg = OcrConfig {
        command: script.to_string_lossy().to_string(),
        languages: "eng,spa".into(),
        ..Default::default()
    };
    let t = Tesseract::detect(&cfg).unwrap();
    assert_eq!(t.languages, "eng+spa");
    std::fs::remove_dir_all(&dir).ok();
}

/// The opening by brute force: for each pixel, the best window minimum
/// over the windows of `k` that contain it.
fn opening_slow(x: &[u8], k: usize) -> Vec<u8> {
    let n = x.len();
    (0..n)
        .map(|j| {
            (j.saturating_sub(k - 1)..=j)
                .filter(|&i| i + k <= n)
                .map(|i| *x[i..i + k].iter().min().unwrap())
                .max()
                .unwrap_or(0)
        })
        .collect()
}

#[test]
fn the_fast_opening_matches_brute_force() {
    let mut rng = 12345u32;
    let mut next = || {
        rng = rng.wrapping_mul(1_103_515_245).wrapping_add(12345);
        (rng >> 16) as u8
    };
    for &(n, k) in &[
        (1, 1),
        (5, 5),
        (10, 3),
        (97, 7),
        (200, 40),
        (64, 63),
        (130, 41),
    ] {
        for _ in 0..20 {
            // Runs of ink between gaps, like a row of a page.
            let x: Vec<u8> = (0..n)
                .map(|_| if next() < 90 { 0 } else { next() })
                .collect();
            let mut out = vec![0; n];
            opening(&x, k, &mut out, &mut Scratch::default());
            assert_eq!(out, opening_slow(&x, k), "n={n} k={k} x={x:?}");
        }
    }
}

#[test]
fn rules_are_erased_and_letters_are_kept() {
    let (w, h) = (800u32, 60u32);
    let mut img = image::GrayImage::from_pixel(w, h, image::Luma([255]));
    // A blank to write on: 300 pixels long, 2 thick, mid-grey edge.
    for x in 100..400 {
        img.put_pixel(x, 30, image::Luma([0]));
        img.put_pixel(x, 31, image::Luma([120]));
    }
    // A letter: a short bar (an "e" crossbar or a dash) and a tall stem.
    for x in 500..530 {
        img.put_pixel(x, 20, image::Luma([0]));
    }
    for y in 5..50 {
        img.put_pixel(600, y, image::Luma([0]));
    }
    erase_rules(&mut img);
    assert!(
        (100..400).all(|x| img.get_pixel(x, 30).0[0] == 255 && img.get_pixel(x, 31).0[0] == 255)
    );
    assert!(
        (500..530).all(|x| img.get_pixel(x, 20).0[0] == 0),
        "short strokes stay"
    );
    assert!(
        (5..50).all(|y| img.get_pixel(600, y).0[0] == 0),
        "vertical strokes stay"
    );
}

#[test]
fn a_stroke_crossing_a_rule_keeps_its_pixels_off_the_rule() {
    let mut img = image::GrayImage::from_pixel(800, 40, image::Luma([255]));
    for x in 50..750 {
        img.put_pixel(x, 20, image::Luma([0]));
    }
    for y in 0..40 {
        img.put_pixel(300, y, image::Luma([0]));
    }
    erase_rules(&mut img);
    assert_eq!(img.get_pixel(299, 20).0[0], 255);
    assert_eq!(img.get_pixel(300, 10).0[0], 0);
    assert_eq!(img.get_pixel(300, 30).0[0], 0);
}

#[test]
fn big_letters_on_a_small_picture_keep_their_bars() {
    // The bars of E and L here are 40 pixels long and 8 thick: as long as a
    // short blank, but a letter's proportions.
    let before = crate::ocr::test_text::render("HELLO WORLD");
    let mut after = before.clone();
    erase_rules(&mut after);
    assert_eq!(after, before);
}

#[test]
fn a_thick_bar_is_kept_and_a_thin_one_of_the_same_length_erased() {
    let mut img = image::GrayImage::from_pixel(600, 100, image::Luma([255]));
    for x in 50..250 {
        for y in 10..30 {
            img.put_pixel(x, y, image::Luma([0])); // 200 x 20: ratio 10
        }
        for y in 60..63 {
            img.put_pixel(x, y, image::Luma([0])); // 200 x 3: ratio 67
        }
    }
    erase_rules(&mut img);
    assert_eq!(img.get_pixel(100, 20).0[0], 0);
    assert_eq!(img.get_pixel(100, 61).0[0], 255);
}

#[test]
fn empty_output_is_an_empty_page() {
    let p = parse_tsv("", 0.0);
    assert_eq!((p.words, p.mean_confidence, p.text.as_str()), (0, 0.0, ""));
}

#[test]
fn a_picture_is_sent_as_a_pgm() {
    let g = image::GrayImage::from_pixel(3, 2, image::Luma([7]));
    let bytes = pgm(&g);
    assert!(bytes.starts_with(b"P5\n3 2\n255\n"));
    assert_eq!(bytes.len(), "P5\n3 2\n255\n".len() + 6);
}

#[test]
fn detection_says_why_there_is_no_ocr() {
    let off = OcrConfig {
        command: String::new(),
        ..Default::default()
    };
    assert!(Tesseract::detect(&off).unwrap_err().contains("turned off"));
    let missing = OcrConfig {
        command: "definitely-not-a-tesseract".into(),
        ..Default::default()
    };
    assert!(Tesseract::detect(&missing)
        .unwrap_err()
        .contains("not installed"));
}

#[cfg(unix)]
#[test]
fn a_missing_language_names_what_is_installed() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("meno-fake-tess-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("tesseract");
    std::fs::write(
        &script,
        "#!/bin/sh\necho 'List of available languages in \"/x\" (3):'\necho eng\necho osd\necho spa\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let cmd = script.to_string_lossy().to_string();
    let cfg = |languages: &str| OcrConfig {
        command: cmd.clone(),
        languages: languages.into(),
        ..Default::default()
    };
    assert!(Tesseract::detect(&cfg("eng+spa")).is_ok());
    let err = Tesseract::detect(&cfg("eng+fra")).unwrap_err();
    assert!(err.contains("no language data for fra"), "{err}");
    assert!(err.contains("installed: eng, spa"), "{err}");
    std::fs::remove_dir_all(&dir).ok();
}

/// Needs a real Tesseract with English data; skipped when there is none.
#[test]
fn real_tesseract_reads_a_rendered_line_when_it_is_installed() {
    let cfg = OcrConfig::default();
    let Ok(t) = Tesseract::detect(&cfg) else {
        eprintln!("skipped: no tesseract");
        return;
    };
    // Black text on white, drawn with a built-in 5x7 bitmap font scaled up.
    let img = crate::ocr::test_text::render("HELLO WORLD");
    let page = t.read(&DynamicImage::ImageLuma8(img)).unwrap();
    assert!(
        page.text.to_uppercase().contains("HELLO"),
        "read {:?}",
        page.text
    );
    assert!(page.ink > BLANK_INK);
}
