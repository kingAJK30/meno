//! The deck screen's categories: add, rename, merge, delete, and the model's
//! proposal for merging many narrow topics into a few.

use super::support::*;
use meno_core::input::KeyCode;

const DECK: &str =
    "# Deck: Bio\n\nQ: a?\nA: b\nTags: concept:Cells\n\nQ: c?\nA: d\nTags: concept:Genes\n";

fn categories(t: &TestApp) -> Vec<String> {
    let deck = t.app.store.decks().unwrap().remove(0).id;
    let mut list = t.app.store.categories(deck).unwrap();
    list.sort();
    list
}

#[test]
fn the_deck_screen_leads_with_categories_and_the_question_list_is_one_key_away() {
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    t.open_deck();
    let s = t.text();
    assert!(s.contains("Cells") && s.contains("Genes"), "{s}");
    assert!(!s.contains("a?"), "the questions are not listed: {s}");
    t.key('l');
    assert!(t.text().contains("a?"), "{}", t.text());
    t.code(KeyCode::Esc);
    assert_eq!(
        t.screen_name(),
        "deck",
        "Esc goes back to the categories first"
    );
    assert!(t.text().contains("Cells"), "{}", t.text());
}

#[test]
fn categories_are_added_renamed_merged_and_deleted() {
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    t.open_deck();
    t.key('c');
    t.type_str("Energy");
    t.enter();
    assert_eq!(categories(&t), ["Cells", "Energy", "Genes"]);

    // Rename the one under the cursor (Cells, the first weakest by name).
    t.key('r');
    t.ctrl('u');
    t.type_str("Cell biology");
    t.enter();
    assert_eq!(categories(&t), ["Cell biology", "Energy", "Genes"]);

    // Naming it after another category merges the two.
    t.key('r');
    t.ctrl('u');
    t.type_str("genes");
    t.enter();
    assert_eq!(categories(&t), ["Energy", "Genes"]);
    let deck = t.app.store.decks().unwrap().remove(0).id;
    let counts = t.app.store.category_counts(deck).unwrap();
    assert!(counts.contains(&("Genes".to_string(), 2)), "{counts:?}");

    // Delete, moving its questions to another category.
    t.key('j'); // Genes
    t.key('d');
    t.type_str("Energy");
    t.enter();
    assert_eq!(categories(&t), ["Energy"]);
    let counts = t.app.store.category_counts(deck).unwrap();
    assert_eq!(counts, [("Energy".to_string(), 2)]);
    assert_eq!(
        t.app.store.items(deck).unwrap().len(),
        2,
        "no question is lost"
    );
}

#[test]
fn deleting_to_a_category_that_does_not_exist_says_so_and_changes_nothing() {
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    t.open_deck();
    t.key('d');
    t.type_str("Nonsense");
    t.enter();
    assert!(
        t.status_text().contains("no other category"),
        "{}",
        t.status_text()
    );
    assert_eq!(categories(&t), ["Cells", "Genes"]);
}

#[test]
fn the_model_can_propose_merging_narrow_topics_and_nothing_changes_until_yes() {
    let plan = r#"{"Biology basics": ["Cells", "Genes"]}"#;
    let mut t = TestApp::new(DECK, quiet(), vec![plan]);
    t.open_deck();
    t.key('T');
    t.job();
    assert!(
        t.text().contains("Merge 2 topics into 1 categories"),
        "{}",
        t.text()
    );
    assert_eq!(categories(&t), ["Cells", "Genes"], "not yet");
    t.key('y');
    assert_eq!(categories(&t), ["Biology basics"]);
}

#[test]
fn a_deck_with_many_narrow_topics_suggests_merging_them() {
    let mut src = String::from("# Deck: Wide\n");
    for i in 0..12 {
        src.push_str(&format!("\nQ: q{i}?\nA: a\nTags: concept:Topic {i}\n"));
    }
    let mut t = TestApp::new(&src, quiet(), vec![]);
    t.open_deck();
    assert!(t.status_text().contains("Press T"), "{}", t.status_text());
}
