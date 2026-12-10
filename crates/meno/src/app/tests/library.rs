//! The library, importing and exporting, stats, and rendering at awkward sizes.

use ratatui::crossterm::event::KeyCode;

use super::support::{quick, quiet, TestApp};
use crate::app::{Modal, Screen};

const DECK: &str = "# Deck: Bio\nTags: cells\n\nQ: What organelle produces ATP?\nA: Mitochondria\nWhy: Oxidative phosphorylation.\n";

#[test]
fn a_deck_is_imported_through_the_file_picker() {
    let mut t = TestApp::new("", quiet(), vec![]);
    assert!(t.text().contains("No decks yet"));
    let dir = std::env::temp_dir().join(format!("meno-app-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("bio.txt"), DECK).unwrap();
    std::fs::write(dir.join("broken.txt"), "Q: no answer\n").unwrap();
    std::fs::write(dir.join("readme.pdf"), "x").unwrap();
    t.app.import_dir = dir.clone();

    t.key('i');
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
    t.key('i');
    t.type_str("broken");
    t.code(KeyCode::Down);
    assert!(t.text().contains("Can't import this"), "{}", t.text());
    t.enter();
    assert!(t.status_is_error());

    // Esc backs out without importing anything.
    t.key('i');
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
        text.contains("cells"),
        "the deck tag appears in accuracy by tag: {text}"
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
    t.enter();
    t.key('E');
    assert!(matches!(t.app.modal, Some(Modal::Prompt { .. })));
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
    let mut t = TestApp::new(DECK, quick(), vec![]);
    for (w, h) in [(20u16, 6u16), (60, 15), (140, 50)] {
        t.text_at(w, h);
    }
    t.key('?');
    t.text_at(30, 8);
    t.key('x'); // any key closes help
    t.enter();
    for _ in 0..3 {
        t.text_at(40, 10);
        t.key('t');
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

#[test]
fn every_screen_has_a_key_hint_next_to_its_handlers() {
    let mut t = TestApp::new(DECK, quick(), vec![]);
    assert!(
        t.app.hint().contains("n endless"),
        "library: {}",
        t.app.hint()
    );
    t.key('?');
    assert_eq!(
        t.app.hint(),
        "Enter confirm · Esc cancel",
        "a modal overrides the screen's hint"
    );
    t.key('x'); // any key closes help
    t.enter();
    assert!(t.app.hint().contains("t test"), "deck: {}", t.app.hint());
    t.key('t');
    assert!(
        t.app.hint().contains("Enter submit"),
        "answering: {}",
        t.app.hint()
    );
    t.type_str("mito");
    t.enter();
    assert!(
        t.app.hint().contains("Enter next"),
        "feedback: {}",
        t.app.hint()
    );
}
