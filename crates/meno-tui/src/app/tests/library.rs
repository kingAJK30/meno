//! The library, importing and exporting, stats, and rendering at awkward sizes.

use meno_core::input::KeyCode;

use super::support::{quiet, TestApp};
use crate::app::{Modal, Screen};

const DECK: &str = "# Deck: Bio\nTags: cells\n\nQ: What organelle produces ATP?\nA: Mitochondria\nWhy: Oxidative phosphorylation.\n";

#[test]
fn a_deck_is_imported_through_the_file_picker() {
    let mut t = TestApp::new("", quiet(), vec![]);
    assert!(t.text().contains("Welcome to Meno"));
    let dir = std::env::temp_dir().join(format!("meno-app-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("bio.txt"), DECK).unwrap();
    std::fs::write(dir.join("broken.txt"), "Q: no answer\n").unwrap();
    std::fs::write(dir.join("readme.pdf"), "x").unwrap();
    t.app.import_dir = dir.clone();

    t.key('N');
    t.key('f');
    let text = t.text();
    assert!(
        text.contains("bio.txt") && text.contains("broken.txt"),
        "{text}"
    );
    assert!(
        !text.contains("readme.pdf"),
        "non-deck files are hidden by default"
    );
    t.type_str("bio");
    t.code(KeyCode::Down); // past ".."
    assert!(
        t.text().contains("Will import \"Bio\" · 1 question"),
        "{}",
        t.text()
    );
    t.enter();
    assert!(t.app.modal.is_none());
    assert!(t.text().contains("Bio"), "{}", t.text());
    assert!(t.status_text().contains("Imported"));

    // A file that cannot be imported says why in the picker, and again if you insist.
    t.key('N');
    t.key('f');
    t.type_str("broken");
    t.code(KeyCode::Down);
    assert!(t.text().contains("Can't import this"), "{}", t.text());
    t.enter();
    assert!(t.status_is_error());

    // Esc backs out without importing anything.
    t.key('N');
    t.key('f');
    t.code(KeyCode::Esc);
    assert!(t.app.modal.is_none());
    assert_eq!(t.app.store.decks().unwrap().len(), 1);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_stats_screen_shows_decks_streak_and_returns() {
    let mut t = TestApp::new(
        "# Deck: Bio\nTags: cells\n\nQ: a?\nA: a\n\nC: {{x}} marks\n",
        quiet(),
        vec![],
    );
    t.open_deck();
    t.key('f');
    for _ in 0..2 {
        t.key(' '); // reveal
        t.key('3'); // good
    }
    t.enter(); // results -> deck
    t.code(KeyCode::Esc); // -> library
    t.key('S');
    assert_eq!(t.screen_name(), "stats");
    let text = t.text();
    assert!(text.contains("1 day streak"), "{text}");
    assert!(text.contains("Bio") && text.contains("100%"), "{text}");
    assert!(
        !text.contains("Accuracy by tag"),
        "tags are no longer a stat: {text}"
    );
    assert!(text.contains("due, next 7 days"));
    t.code(KeyCode::Esc);
    assert_eq!(t.screen_name(), "library");
}

#[test]
fn a_deck_is_exported_for_anki_from_the_deck_screen() {
    let mut t = TestApp::new(
        "# Deck: Bio\nTags: cells\n\nQ: a?\nA: a\n\nC: {{x}} marks\n",
        quiet(),
        vec![],
    );
    t.open_deck();
    t.app.export_dir = std::env::temp_dir();
    t.key('e');
    t.key('a');
    assert!(
        matches!(t.app.modal, Some(Modal::FilePicker(_))),
        "a folder is chosen first"
    );
    t.ctrl('d'); // save in the folder being browsed
    assert!(matches!(t.app.modal, Some(Modal::Prompt { .. })));
    let suggested = t.text();
    assert!(suggested.contains("Bio-anki.txt"), "{suggested}");
    let out = std::env::temp_dir().join(format!("meno-anki-{}.txt", std::process::id()));
    t.ctrl('u'); // replace the suggested file name
    t.type_str(out.to_str().unwrap());
    t.enter();
    assert!(t.status_text().contains("2 notes"), "{}", t.status_text());
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.starts_with("#separator:tab"));
    assert!(text.contains("Cloze\t{{c1::x}} marks"));
    std::fs::remove_file(&out).ok();
}

#[test]
fn every_screen_renders_at_awkward_sizes_without_panicking() {
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    for (w, h) in [(20u16, 6u16), (60, 15), (140, 50)] {
        t.text_at(w, h);
    }
    t.key('?');
    t.text_at(30, 8);
    t.key('x'); // any key closes help
    t.open_deck();
    for _ in 0..3 {
        t.text_at(40, 10);
        t.key('n');
        t.type_str("x");
        t.enter();
        t.text_at(40, 10);
        t.code(KeyCode::Esc);
        if matches!(t.app.screen, Screen::Results(_)) {
            t.enter();
        }
        if t.app.modal.is_some() {
            t.key('n');
        }
    }
    t.key('s');
    t.text_at(40, 10);
}

/// A footer must fit one line of an ordinary window, so it stays a few keys.
const FOOTER_MAX: usize = 66;

#[test]
fn every_screen_has_a_short_key_hint_next_to_its_handlers() {
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    let mut seen = Vec::new();
    let mut check = |t: &TestApp, must: &[&str]| {
        let h = t.app.hint();
        for m in must {
            assert!(h.contains(m), "{m:?} missing from {h:?}");
        }
        seen.push(h);
    };
    check(
        &t,
        &["Enter study", "o open", "N new deck", "? more", "q quit"],
    );
    t.key('?');
    assert_eq!(
        t.app.hint(),
        "Enter confirm · Esc cancel",
        "a modal overrides the screen's hint"
    );
    t.key('x'); // any key closes help
    t.open_deck();
    check(
        &t,
        &["n study", "m style", "a add notes", "? more", "Esc back"],
    );
    t.key('n');
    check(&t, &["Enter submit", "Esc end"]);
    t.type_str("mito");
    t.enter();
    check(&t, &["Enter next", "e edit", "d delete", "? more"]);
    for h in &seen {
        assert!(
            h.chars().count() <= FOOTER_MAX,
            "{} chars is too long for one line: {h:?}",
            h.chars().count()
        );
    }
}

#[test]
fn the_keys_left_off_the_footer_still_work_and_are_in_the_help() {
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    // Library: stats and settings are not in the footer but are bound.
    assert!(!t.app.hint().contains("stats") && !t.app.hint().contains("settings"));
    t.key('S');
    assert_eq!(t.screen_name(), "stats");
    t.code(KeyCode::Esc);
    t.key('s');
    assert_eq!(t.screen_name(), "settings");
    t.code(KeyCode::Esc);
    // The help names them.
    t.key('?');
    let help = t.text_at(120, 40);
    for word in ["stats", "settings", "flashcards", "new deck"] {
        assert!(help.contains(word), "help should mention {word:?}:\n{help}");
    }
    t.key('x');
    // The deck's help is about the deck, not the library.
    t.open_deck();
    t.key('?');
    let help = t.text_at(120, 40);
    for word in ["question style", "export", "categories"] {
        assert!(
            help.contains(word),
            "the deck help should mention {word:?}:\n{help}"
        );
    }
    assert!(
        !help.contains("new deck"),
        "and not the library's keys:\n{help}"
    );
    t.key('x');
    // A key left off the footer still works, and `?` is there while reading feedback too.
    t.key('n');
    t.type_str("zzz");
    t.enter();
    assert!(t.app.modal.is_none());
    t.key('?');
    assert!(t.app.modal.is_some(), "? opens the help after an answer");
    let help = t.text_at(120, 40);
    assert!(
        help.contains("overrule the mark") && help.contains("critique"),
        "{help}"
    );
    t.key('x');
    assert!(t.in_feedback(), "and closing it returns to the answer");
}

#[test]
fn enter_on_a_deck_starts_studying_it_endlessly() {
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    assert!(t.text().contains("Ready to study"), "{}", t.text());
    t.enter();
    assert_eq!(t.screen_name(), "run");
    t.code(KeyCode::Esc);
    t.key('y');
    t.key('o');
    assert_eq!(t.screen_name(), "deck", "o opens the deck");
}

#[test]
fn a_question_is_edited_and_another_added_from_the_deck_screen() {
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    t.key('o');
    t.key('l');
    t.enter(); // edit the selected question
    assert!(t.text().contains("Edit question"), "{}", t.text());
    t.ctrl('u'); // not an editing key here: ignored
    for _ in 0..200 {
        t.code(KeyCode::Backspace);
    }
    t.type_str("Q: Powerhouse?");
    t.enter();
    t.type_str("A: Mitochondria");
    t.ctrl('s');
    assert!(t.app.modal.is_none(), "{}", t.text());
    assert_eq!(
        t.app.store.item(1).unwrap().unwrap().draft.prompt,
        "Powerhouse?"
    );
    t.key('+');
    for _ in 0..20 {
        t.code(KeyCode::Backspace);
    }
    t.type_str("Q: New one?");
    t.enter();
    t.type_str("A: yes");
    t.ctrl('s');
    assert_eq!(t.app.store.items(1).unwrap().len(), 2);
    // Something unreadable keeps the editor open with the reason.
    t.enter();
    for _ in 0..200 {
        t.code(KeyCode::Backspace);
    }
    t.type_str("not a question");
    t.ctrl('s');
    assert!(t.app.modal.is_some() && t.status_is_error());
}

#[test]
fn an_unreachable_model_shows_a_one_line_banner_on_the_library() {
    let mut cfg = quiet();
    cfg.llm.base_url = "http://127.0.0.1:1/v1".into();
    cfg.llm.timeout_secs = 2;
    let mut t = TestApp::new(DECK, cfg, vec![]);
    t.app.check_connection();
    t.job();
    assert!(
        t.text().contains("Can't reach your AI model"),
        "{}",
        t.text()
    );
    assert_eq!(t.screen_name(), "library", "nothing is blocked");
}

/// No key does anything the footer does not list. Checked by pressing every
/// printable character on a fresh app and expecting nothing to happen unless
/// the key is in the screen's table (or is a known repeat of one that is).
fn assert_no_unbound_keys(screen: &str, bound: fn(char) -> bool, open_deck: bool) {
    for c in (' '..='~').filter(|c| !bound(*c)) {
        let mut t = TestApp::new(DECK, quiet(), vec![]);
        if open_deck {
            t.open_deck();
        }
        t.key(c);
        assert!(
            t.screen_name() == screen && t.app.modal.is_none() && t.status_text().is_empty(),
            "{screen}: `{c}` does something but is not in the key table"
        );
    }
}

#[test]
fn no_key_outside_the_tables_does_anything() {
    assert_no_unbound_keys("library", crate::app::library::binds, false);
    assert_no_unbound_keys("deck", crate::app::deck::binds, true);
}

// ------------------------------------------------------------------ first run

/// A first run: nothing set up, no config file, and no model to talk to. Whatever
/// the person tries must end in something useful or in a sentence they can act
/// on, never in a raw error or a dead end.
#[test]
fn a_first_run_with_nothing_set_up_and_no_model_still_gets_you_studying() {
    let mut cfg = meno_core::config::Config::default();
    cfg.ocr.command = String::new();
    let mut t = TestApp::new("", cfg, vec![]); // every model call fails
    let welcome = t.text();
    assert!(welcome.contains("Welcome to Meno"), "{welcome}");
    assert!(
        welcome.contains("press s") && welcome.contains("press N"),
        "the first steps are on screen: {welcome}"
    );
    assert!(
        welcome.contains("No model yet?") && welcome.contains("flashcards"),
        "and what works without a model: {welcome}"
    );
    assert!(!welcome.contains("Import (i)"), "no stale key names");

    // Make a deck from a file: no model needed.
    let dir = std::env::temp_dir().join(format!("meno-first-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("bio.txt"), DECK).unwrap();
    t.app.import_dir = dir.clone();
    t.key('N');
    assert!(t.text().contains("From a deck file"), "{}", t.text());
    t.key('f');
    t.type_str("bio");
    t.code(KeyCode::Down);
    t.enter();
    assert!(t.status_text().contains("Imported"), "{}", t.status_text());

    // Flashcards need nothing but the deck.
    t.open_deck();
    t.key('f');
    t.key(' ');
    t.key('3');
    assert_eq!(t.screen_name(), "results");
    t.enter();

    // Studying works too. A wrong answer is marked; the explanation cannot be
    // written, and that is quiet rather than an error in the middle of studying.
    t.key('n');
    t.type_str("ribosome");
    t.enter();
    for _ in 0..4 {
        if t.verdict().is_some() {
            break;
        }
        t.job(); // the second look and the explanation both fail
    }
    assert_eq!(t.verdict(), Some(false), "an obvious miss stays a miss");
    let screen = t.text();
    assert!(
        screen.contains("Incorrect") && screen.contains("Mitochondria"),
        "it still says what was expected: {screen}"
    );
    assert!(
        !screen.contains("error") && !screen.contains("Error") && !screen.contains("unreachable"),
        "no raw error mid-question: {screen}"
    );
    // The way out of the question still works.
    t.enter();
    t.code(KeyCode::Esc);
    assert!(matches!(t.app.screen, Screen::Results(_) | Screen::Deck(_)));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn making_a_deck_from_notes_with_no_model_says_what_to_do() {
    let mut cfg = meno_core::config::Config::default();
    cfg.ocr.command = String::new();
    let mut t = TestApp::new("", cfg, vec![]);
    let dir = std::env::temp_dir().join(format!("meno-first-notes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("cells.md"), "Mitochondria make ATP for the cell.").unwrap();
    t.app.import_dir = dir.clone();
    t.key('N');
    t.key('n');
    t.type_str("Cells");
    t.enter();
    t.type_str("cells");
    t.code(KeyCode::Down);
    t.enter();
    t.job(); // the notes are read
    t.job(); // writing questions fails: there is no model
    let said = t.status_text();
    assert!(t.status_is_error(), "{said}");
    assert!(
        said.contains("AI model") || said.contains("Settings"),
        "it points at the model: {said}"
    );
    assert!(
        !said.contains("Error code") && !said.contains("os error"),
        "no raw error: {said}"
    );
    // The deck and its note were kept, so nothing is lost by the failure.
    let deck = t.app.store.decks().unwrap();
    assert_eq!(deck.len(), 1);
    assert_eq!(t.app.store.notes(deck[0].id).unwrap().len(), 1);
    std::fs::remove_dir_all(&dir).ok();
}
