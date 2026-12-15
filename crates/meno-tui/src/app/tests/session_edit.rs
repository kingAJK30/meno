//! Editing, deleting and checking the source of a question without leaving
//! the session, and the explanation of a wrong answer.

use meno_core::input::KeyCode;

use super::support::{quiet, TestApp};
use crate::app::Modal;

const DECK: &str = "# Deck: Bio\n\nQ: What organelle produces ATP?\nA: Mitochondria\nWhy: Stored words.\n\nQ: What builds proteins?\nA: Ribosome\n";

/// A test of the deck, with its first question answered wrongly.
fn after_a_wrong_answer(replies: Vec<&'static str>) -> TestApp {
    let mut t = TestApp::new(DECK, quiet(), replies);
    t.open_deck();
    t.key('n');
    t.type_str("nope");
    t.enter();
    assert_eq!(t.verdict(), Some(false));
    t
}

#[test]
fn e_opens_the_editor_and_saving_changes_the_question_in_the_deck_and_on_screen() {
    let mut t = after_a_wrong_answer(vec!["Not that."]);
    let id = t.item().id;
    t.key('e');
    assert!(matches!(t.app.modal, Some(Modal::EditItem { id: Some(i), .. }) if i == id));
    t.code(KeyCode::Enter);
    t.type_str("Tags: fixed");
    t.ctrl('s');
    assert!(t.app.modal.is_none(), "the editor closed");
    assert_eq!(t.screen_name(), "run", "still in the session");
    assert_eq!(
        t.item().draft.tags,
        ["fixed"],
        "the question on screen changed"
    );
    assert_eq!(t.app.store.item(id).unwrap().unwrap().draft.tags, ["fixed"]);
}

#[test]
fn escape_in_the_editor_changes_nothing_and_stays_in_the_session() {
    let mut t = after_a_wrong_answer(vec!["Not that."]);
    t.key('e');
    t.type_str("junk");
    t.code(KeyCode::Esc);
    assert!(t.app.modal.is_none());
    assert_eq!(t.screen_name(), "run");
    assert!(t.item().draft.tags.is_empty());
}

#[test]
fn d_asks_twice_then_deletes_the_question_and_moves_on() {
    let mut t = after_a_wrong_answer(vec!["Not that."]);
    let id = t.item().id;
    t.key('d');
    assert!(t.status_text().contains("again"), "{}", t.status_text());
    assert!(
        t.app.store.item(id).unwrap().is_some(),
        "one press deletes nothing"
    );
    t.key('d');
    assert!(
        t.app.store.item(id).unwrap().is_none(),
        "the second press does"
    );
    assert_eq!(t.screen_name(), "run");
    assert_ne!(t.item().id, id, "on to the other question");
    assert_eq!(
        t.recorded(),
        0,
        "nothing was recorded for the deleted question"
    );
}

#[test]
fn the_why_stored_with_a_question_is_never_shown_the_model_explains_instead() {
    let mut t = after_a_wrong_answer(vec![
        "INCORRECT",
        "You named the protein factory, not the power plant.",
    ]);
    assert!(
        !t.text().contains("Stored words"),
        "the stored Why stays hidden: {}",
        t.text()
    );
    t.job();
    let text = t.text();
    assert!(text.contains("Why"), "{text}");
    assert!(text.contains("protein factory"), "{text}");
}

#[test]
fn the_note_a_question_came_from_is_cited_with_its_passage() {
    let mut t = TestApp::new(DECK, quiet(), vec!["Not that."]);
    let deck = t.app.store.decks().unwrap()[0].id;
    let text = "Cells burn fuel. The mitochondrion produces most of the cell's ATP. Ribosomes build proteins.";
    let note = t
        .app
        .store
        .add_note(deck, "cells.md", text, &[text.to_string()])
        .unwrap();
    for item in t.app.store.items(deck).unwrap() {
        t.app.store.link_item_to_note(item.id, Some(note)).unwrap();
    }
    t.open_deck();
    t.key('n');
    t.type_str("nope");
    t.enter();
    let shown = t.text();
    assert!(shown.contains("Source: cells.md"), "{shown}");
    assert!(
        shown.contains("The mitochondrion produces most of the cell's ATP")
            || shown.contains("Ribosomes build proteins"),
        "{shown}"
    );
}

#[test]
fn the_stats_screen_lists_the_questions_missed_and_accuracy_by_type() {
    let mut t = after_a_wrong_answer(vec!["Not that."]);
    t.job();
    t.enter(); // record the miss and go on
    t.app.open_stats();
    assert_eq!(t.screen_name(), "stats");
    let text = t.text_at(120, 40);
    assert!(text.contains("Questions to work on"), "{text}");
    // The deck is shuffled, so whichever question came first is the one missed.
    let missed = t.app.store.stats(chrono::Utc::now(), 0).unwrap().weak;
    assert_eq!(missed.len(), 1);
    assert!(text.contains(&missed[0].prompt), "{text}");
    assert!(text.contains(" 1/1 "), "{text}");
    assert!(text.contains("Accuracy by question type"), "{text}");
    assert!(text.contains("Short answer"), "{text}");
}

// ------------------------------------------------------ question style, per deck

use meno_core::config::{Difficulty, QuestionType};

#[test]
fn m_on_the_deck_screen_chooses_how_new_questions_are_written() {
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    t.open_deck();
    assert!(
        !t.text().contains("new:"),
        "nothing is shown for the default"
    );
    t.key('m');
    assert!(matches!(t.app.modal, Some(Modal::Style(_))));
    assert!(t.text().contains("Question style for this deck"));
    t.code(KeyCode::Down);
    t.code(KeyCode::Down);
    t.key(' '); // Hard
    t.code(KeyCode::Down); // Short answer
    t.key(' '); // untick it
    t.code(KeyCode::Down);
    t.code(KeyCode::Down); // Multiple choice
    t.key(' '); // untick it
    t.enter();
    assert!(t.app.modal.is_none());
    let id = t.app.store.decks().unwrap()[0].id;
    let style = t.app.store.deck_style(id).unwrap();
    assert_eq!(style.difficulty, [Difficulty::Hard]);
    assert_eq!(style.types, [QuestionType::Cloze]);
    assert!(
        t.status_text().contains("hard · Fill in the blank"),
        "{}",
        t.status_text()
    );
    assert!(
        t.text_at(160, 30).contains("new: hard · Fill in the blank"),
        "the deck screen says what it will write"
    );
}

#[test]
fn escape_leaves_the_style_alone_and_the_picker_reopens_as_it_was_saved() {
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    t.open_deck();
    t.key('m');
    t.key(' '); // Easy, not saved
    t.code(KeyCode::Esc);
    let id = t.app.store.decks().unwrap()[0].id;
    assert!(t.app.store.deck_style(id).unwrap().is_default());
    t.key('m');
    t.key(' ');
    t.enter();
    t.key('m');
    let Some(Modal::Style(form)) = &t.app.modal else {
        panic!("the picker is open");
    };
    assert_eq!(
        form.difficulty,
        [true, false, false],
        "what was saved is ticked"
    );
    assert_eq!(
        form.types,
        [true, true, true],
        "no kinds chosen means all of them"
    );
}

#[test]
fn the_decks_style_steers_the_questions_an_endless_session_asks_for() {
    let mut cfg = quiet();
    cfg.generation.count = 3;
    let mut t = TestApp::new(DECK, cfg, vec!["[]"]);
    t.open_deck();
    t.key('m');
    t.code(KeyCode::Down);
    t.code(KeyCode::Down);
    t.key(' '); // Hard
    t.enter();
    t.key('n'); // study: endless asks for questions at once
    assert_eq!(t.screen_name(), "run");
    t.job();
    let seen = t.llm.seen.lock().unwrap();
    let prompt = &seen[0][1].content;
    assert!(
        prompt.contains("- HARD: reasoning across the material"),
        "{prompt}"
    );
    assert!(
        !prompt.contains("Question types."),
        "every kind was left on: {prompt}"
    );
}
