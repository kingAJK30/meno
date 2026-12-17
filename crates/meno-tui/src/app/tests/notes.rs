//! Making decks from notes, and moving decks in and out as `.meno` files.

use meno_core::input::KeyCode;

use super::support::{quiet, TestApp, GOOD};
use crate::app::Modal;

const CATS: &str = r#"["Cells","Energy"]"#;
const GEN: &str = r#"[{"type":"short","question":"What makes ATP?","answers":["Mitochondria"]}]"#;
const DECK: &str = "# Deck: Bio\n\nQ: What organelle produces ATP?\nA: Mitochondria\n";

fn folder(tag: &str, files: &[(&str, &[u8])]) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("meno-notes-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (name, body) in files {
        std::fs::write(dir.join(name), body).unwrap();
    }
    dir
}

/// Press N, choose "from your notes", name the deck, and choose `file` in the picker.
fn new_deck(t: &mut TestApp, name: &str, dir: &std::path::Path, file: &str) {
    t.app.import_dir = dir.to_path_buf();
    t.key('N');
    t.key('n');
    t.type_str(name);
    t.enter();
    assert!(
        matches!(t.app.modal, Some(Modal::FilePicker(_))),
        "picks notes next"
    );
    t.type_str(file);
    t.code(KeyCode::Down);
    t.enter();
}

#[test]
fn a_new_deck_is_made_from_notes_and_the_model_writes_its_questions() {
    let dir = folder(
        "new",
        &[("cells.md", b"Mitochondria make ATP."), ("x.exe", b"no")],
    );
    let mut t = TestApp::new("", quiet(), vec![CATS, GEN, GOOD]);
    assert!(t.text().contains("Make a deck from your notes"));

    new_deck(&mut t, "Cells", &dir, "cells");
    assert_eq!(
        t.screen_name(),
        "deck",
        "you land on the new deck while it works"
    );
    assert!(t.status_text().contains("Reading notes"));

    t.job(); // the notes are read and stored
    let deck = t.app.store.decks().unwrap().remove(0);
    assert_eq!(deck.name, "Cells");
    assert_eq!(t.app.store.notes(deck.id).unwrap()[0].filename, "cells.md");
    assert!(
        t.status_text().contains("Writing 20 questions"),
        "{}",
        t.status_text()
    );

    t.job(); // the questions arrive
    let items = t.app.store.items(deck.id).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].draft.prompt, "What makes ATP?");
    let note = t.app.store.notes(deck.id).unwrap()[0].id;
    assert_eq!(t.app.store.item_note(items[0].id).unwrap(), Some(note));
    assert!(t.llm.seen.lock().unwrap()[1][1]
        .content
        .contains("Mitochondria make ATP."));
    assert!(
        t.text().contains("Notes · 1"),
        "the deck shows its notes: {}",
        t.text()
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_whole_folder_can_be_added_with_ctrl_d() {
    let dir = folder(
        "dir",
        &[("a.md", b"alpha"), ("b.txt", b"beta"), ("c.bin", b"x")],
    );
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    t.app.import_dir = dir.clone();
    t.key('\n');
    t.open_deck(); // open the deck
    t.key('a');
    t.ctrl('d');
    t.job();
    let deck = t.app.store.decks().unwrap().remove(0);
    let names: Vec<_> = t
        .app
        .store
        .notes(deck.id)
        .unwrap()
        .into_iter()
        .map(|n| n.filename)
        .collect();
    assert_eq!(names, vec!["a.md", "b.txt"]);
    assert!(
        t.status_text().contains("Added 2 notes"),
        "{}",
        t.status_text()
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn unreadable_notes_say_why_and_a_new_deck_with_no_notes_writes_nothing() {
    let dir = folder("bad", &[("empty.txt", b"   ")]);
    let mut t = TestApp::new("", quiet(), vec![]);
    new_deck(&mut t, "Empty", &dir, "empty");
    t.job();
    assert!(t.status_is_error());
    assert!(
        t.llm.seen.lock().unwrap().is_empty(),
        "no model call without notes"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_image_is_read_by_the_vision_model_and_checked_before_it_is_kept() {
    let dir = folder("img", &[("slide.png", &png(1, 1))]);
    let mut cfg = quiet();
    cfg.llm.vision_model = "llava".into();
    let mut t = TestApp::new(
        "",
        cfg,
        vec!["Slide text: the nucleus holds DNA.", CATS, GEN, GOOD],
    );
    new_deck(&mut t, "Slides", &dir, "slide");
    t.job();
    assert!(
        matches!(t.app.modal, Some(Modal::Note(_))),
        "the user checks what was read"
    );
    assert!(t.text().contains("the nucleus holds DNA"), "{}", t.text());
    let deck = t.app.store.decks().unwrap().remove(0);
    assert!(
        t.app.store.notes(deck.id).unwrap().is_empty(),
        "nothing saved yet"
    );
    t.key('y');
    assert_eq!(t.app.store.notes(deck.id).unwrap().len(), 1);
    t.job();
    assert_eq!(t.app.store.items(deck.id).unwrap().len(), 1);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn dropping_an_image_note_saves_nothing_and_writes_no_questions() {
    let dir = folder("drop", &[("slide.png", &png(1, 1))]);
    let mut cfg = quiet();
    cfg.llm.vision_model = "llava".into();
    let mut t = TestApp::new("", cfg, vec!["Text."]);
    new_deck(&mut t, "Slides", &dir, "slide");
    t.job();
    t.key('n');
    let deck = t.app.store.decks().unwrap().remove(0);
    assert!(t.app.store.notes(deck.id).unwrap().is_empty());
    assert!(t.status_is_error(), "{}", t.status_text());
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_image_without_a_vision_model_is_refused_with_the_setting_to_change() {
    let dir = folder("novision", &[("slide.png", &png(1, 1))]);
    let mut t = TestApp::new("", quiet(), vec![]);
    new_deck(&mut t, "Slides", &dir, "slide");
    t.job();
    assert!(
        t.status_text().contains("Model for images"),
        "{}",
        t.status_text()
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn notes_can_be_listed_and_deleted_and_their_questions_stay() {
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    let deck = t.app.store.decks().unwrap().remove(0);
    let note = t
        .app
        .store
        .add_note(deck.id, "n.md", "text", &["text".into()])
        .unwrap();
    let item = t.app.store.items(deck.id).unwrap()[0].id;
    t.app.store.link_item_to_note(item, Some(note)).unwrap();
    t.open_deck();
    t.key('l');
    // The notes are on screen beside the questions, with no dialog to open.
    assert!(t.text().contains("n.md"), "{}", t.text());
    assert!(t.text().contains("What organelle produces ATP?"));
    t.key('o'); // the cursor moves to the notes
    t.key('d');
    assert!(
        t.app.store.notes(deck.id).unwrap().len() == 1,
        "asks before deleting a note"
    );
    t.key('y');
    assert!(t.app.store.notes(deck.id).unwrap().is_empty());
    assert!(!t.text().contains("n.md"));
    assert_eq!(t.app.store.items(deck.id).unwrap().len(), 1);
    assert_eq!(t.app.store.item_note(item).unwrap(), None);
}

#[test]
fn importing_a_deck_that_exists_asks_whether_to_replace_it() {
    let dir = folder("clash", &[("bio.txt", DECK.as_bytes())]);
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    t.app.import_dir = dir.clone();
    t.key('N');
    t.key('f');
    t.type_str("bio");
    t.code(KeyCode::Down);
    t.enter();
    assert!(matches!(t.app.modal, Some(Modal::Clash(_))));
    assert!(t.text().contains("already exists"), "{}", t.text());

    t.key('n');
    let names: Vec<_> = t
        .app
        .store
        .decks()
        .unwrap()
        .into_iter()
        .map(|d| d.name)
        .collect();
    assert_eq!(names, vec!["Bio", "Bio (2)"]);

    t.key('N');
    t.key('f');
    t.type_str("bio");
    t.code(KeyCode::Down);
    t.enter();
    t.key('r');
    assert_eq!(
        t.app.store.decks().unwrap().len(),
        2,
        "replace keeps the count"
    );
    t.key('N');
    t.key('f');
    t.type_str("bio");
    t.code(KeyCode::Down);
    t.enter();
    t.code(KeyCode::Esc);
    assert_eq!(
        t.app.store.decks().unwrap().len(),
        2,
        "cancel imports nothing"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_deck_exports_to_meno_with_or_without_progress_and_imports_back() {
    let dir = folder("export", &[]);
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    t.open_deck();
    t.app.export_dir = dir.clone();
    t.key('e');
    t.key('b');
    t.ctrl('d');
    assert!(
        t.text().contains("Bio.meno"),
        "the name is suggested in the chosen folder"
    );
    t.ctrl('u');
    let out = dir.join("full.meno");
    t.type_str(out.to_str().unwrap());
    t.enter();
    assert!(
        t.status_text().contains("Exported 1 questions"),
        "{}",
        t.status_text()
    );

    t.key('e');
    t.key('s');
    t.ctrl('d'); // the folder of the last export is where the browser opens
    t.ctrl('u');
    let shared = dir.join("shared.meno");
    t.type_str(shared.to_str().unwrap());
    t.enter();

    let full = crate::files::read_incoming(&out, None).unwrap().summary();
    let share = crate::files::read_incoming(&shared, None)
        .unwrap()
        .summary();
    assert!(full.progress && !share.progress);
    assert_eq!(share.name, "Bio");
    std::fs::remove_dir_all(&dir).ok();
}

/// A real, tiny PNG: images are decoded before they are sent to the model.
fn png(w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::new();
    image::DynamicImage::new_rgb8(w, h)
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

// ------------------------------------------------- the deck screen: two panes

/// A deck of three questions and one note.
fn deck_with_notes(
    replies: Vec<&'static str>,
) -> (
    TestApp,
    meno_core::store::DeckId,
    Vec<meno_core::store::ItemId>,
) {
    let mut t = TestApp::new(
        "# Deck: Bio\n\nQ: First old?\nA: a\n\nQ: Second kept?\nA: b\n\nQ: Third old?\nA: c\n",
        quiet(),
        replies,
    );
    let deck = t.app.store.decks().unwrap().remove(0).id;
    t.app
        .store
        .add_note(
            deck,
            "cells.md",
            "Mitochondria make ATP.",
            &["Mitochondria make ATP.".to_string()],
        )
        .unwrap();
    let ids: Vec<_> = t
        .app
        .store
        .items(deck)
        .unwrap()
        .into_iter()
        .map(|i| i.id)
        .collect();
    t.open_deck(); // open the deck
    t.key('l'); // the list of questions
    (t, deck, ids)
}

fn questions(t: &TestApp, deck: meno_core::store::DeckId) -> Vec<String> {
    t.app
        .store
        .items(deck)
        .unwrap()
        .into_iter()
        .map(|i| i.draft.prompt)
        .collect()
}

#[test]
fn the_deck_shows_questions_and_notes_side_by_side() {
    let (t, _, _) = deck_with_notes(vec![]);
    let s = t.text();
    assert!(s.contains("Questions") || s.contains("3 questions"), "{s}");
    assert!(
        s.contains("First old?") && s.contains("cells.md"),
        "both at once: {s}"
    );
    assert!(s.contains("Notes · 1"), "{s}");
    assert!(s.contains("3 words"), "{s}");
}

#[test]
fn tab_and_the_arrows_move_the_cursor_between_the_halves() {
    let (mut t, deck, _) = deck_with_notes(vec![]);
    let pane = |t: &TestApp| match &t.app.screen {
        crate::app::Screen::Deck(dv) => dv.focus,
        _ => panic!("not on the deck"),
    };
    assert_eq!(pane(&t), crate::app::Pane::Questions);
    t.code(KeyCode::Tab);
    assert_eq!(pane(&t), crate::app::Pane::Notes);
    assert!(t.text().contains("d delete note"), "{}", t.text());
    t.code(KeyCode::Left);
    assert_eq!(pane(&t), crate::app::Pane::Questions);
    t.code(KeyCode::Right);
    assert_eq!(pane(&t), crate::app::Pane::Notes);
    // In the notes, x and d do not touch the questions.
    t.key('x');
    assert_eq!(questions(&t, deck).len(), 3);
    // Esc still leaves the deck.
    t.code(KeyCode::Esc);
    assert_eq!(t.screen_name(), "library");
}

#[test]
fn regenerate_asks_first_and_says_what_goes() {
    let (mut t, deck, _) = deck_with_notes(vec![]);
    t.key('g');
    t.key('r');
    let s = t.text();
    assert!(
        s.contains("Replace 3 questions with 20 new ones written from your 1 note"),
        "{s}"
    );
    t.key('n');
    assert_eq!(questions(&t, deck).len(), 3, "no is no");
    assert_eq!(t.app.jobs.pending(), 0);
}

#[test]
fn regenerate_replaces_every_question_once_the_new_ones_arrive() {
    let (mut t, deck, _) = deck_with_notes(vec![CATS, GEN, GOOD]);
    t.key('g');
    t.key('r');
    t.key('y');
    assert!(
        t.status_text().contains("old ones stay until"),
        "{}",
        t.status_text()
    );
    assert_eq!(
        questions(&t, deck).len(),
        3,
        "nothing is deleted while waiting"
    );
    t.job();
    let now = questions(&t, deck);
    assert_eq!(now.len(), 1, "{now:?}");
    assert!(
        now.iter().any(|q| q.contains("What makes ATP")),
        "the new one"
    );
    assert!(
        !now.iter().any(|q| q.contains("old?")),
        "the old ones are gone"
    );
    assert!(
        t.status_text().contains("3 questions replaced with 1 new"),
        "{}",
        t.status_text()
    );
    assert!(
        t.text().contains("What makes ATP"),
        "the screen is refreshed"
    );
}

#[test]
fn a_failed_regeneration_changes_nothing() {
    let (mut t, deck, _) = deck_with_notes(vec![]); // the model has nothing to say
    t.key('g');
    t.key('r');
    t.key('y');
    t.job();
    assert_eq!(questions(&t, deck).len(), 3, "{:?}", questions(&t, deck));
    assert!(t.status_is_error());
    assert!(
        t.status_text().contains("your deck is unchanged"),
        "{}",
        t.status_text()
    );
}

#[test]
fn a_regeneration_the_quality_gate_rejects_changes_nothing() {
    const BAD: &str = r#"{"correct":1,"clear":1,"answerable":1,"duplicate":false,"reason":"no"}"#;
    let (mut t, deck, _) = deck_with_notes(vec![GEN, BAD]);
    t.key('g');
    t.key('r');
    t.key('y');
    t.job();
    assert_eq!(questions(&t, deck).len(), 3);
    assert!(t.status_is_error());
    assert!(
        t.status_text().contains("your deck is unchanged"),
        "{}",
        t.status_text()
    );
}

#[test]
fn regenerate_needs_notes() {
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    t.open_deck();
    t.key('g');
    t.key('r');
    assert!(t.status_is_error());
    assert!(t.status_text().contains("no notes"), "{}", t.status_text());
    assert!(t.app.modal.is_none());
}

#[test]
fn several_notes_are_ticked_with_space_and_become_one_deck() {
    let dir = folder(
        "multi",
        &[
            ("a.md", b"Mitochondria make ATP."),
            ("b.md", b"The nucleus holds DNA."),
            ("c.md", b"Skip me."),
        ],
    );
    let mut t = TestApp::new("", quiet(), vec![]);
    t.app.import_dir = dir.clone();
    t.key('N');
    t.key('n');
    t.type_str("Two notes");
    t.enter();
    assert!(matches!(t.app.modal, Some(Modal::FilePicker(_))));
    t.code(KeyCode::Down); // a.md (below ..)
    t.key(' ');
    t.key(' '); // a.md and b.md are ticked
    assert!(t.text().contains("2 ticked"), "{}", t.text());
    t.enter(); // c.md is under the cursor, and counts too
    t.job();
    let deck = t.app.store.decks().unwrap().remove(0);
    let mut names: Vec<String> = t
        .app
        .store
        .notes(deck.id)
        .unwrap()
        .into_iter()
        .map(|n| n.filename)
        .collect();
    names.sort();
    assert_eq!(names, ["a.md", "b.md", "c.md"]);
    std::fs::remove_dir_all(&dir).ok();
}
