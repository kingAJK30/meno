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
    let members: Vec<String> = (0..20).map(|i| format!("Topic {i}")).collect();
    let plan: String = format!(
        "{{{}}}",
        (0..10)
            .map(|g| format!("\"Group {g}\": {}", quoted(&members[g * 2..g * 2 + 2])))
            .collect::<Vec<_>>()
            .join(",")
    );
    let plan: &'static str = Box::leak(plan.into_boxed_str());
    let mut t = TestApp::new(&wide(20), quiet(), vec![plan]);
    t.open_deck();
    t.key('T');
    t.job();
    assert!(
        t.text().contains("Merge 20 topics into 10 categories"),
        "{}",
        t.text()
    );
    assert_eq!(categories(&t).len(), 20, "not yet");
    t.key('y');
    assert_eq!(categories(&t).len(), 10);
}

#[test]
fn a_deck_with_many_narrow_topics_suggests_merging_them() {
    let mut src = String::from("# Deck: Wide\n");
    for i in 0..20 {
        src.push_str(&format!("\nQ: q{i}?\nA: a\nTags: concept:Topic {i}\n"));
    }
    let mut t = TestApp::new(&src, quiet(), vec![]);
    t.open_deck();
    assert!(t.status_text().contains("Press T"), "{}", t.status_text());
}

fn quoted(names: &[String]) -> String {
    let q: Vec<String> = names.iter().map(|n| format!("\"{n}\"")).collect();
    format!("[{}]", q.join(","))
}

fn wide(n: usize) -> String {
    let mut src = String::from("# Deck: Wide\n");
    for i in 0..n {
        src.push_str(&format!("\nQ: q{i}?\nA: a\nTags: concept:Topic {i}\n"));
    }
    src
}

#[test]
fn tidy_is_refused_when_the_categories_are_already_few_enough() {
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    t.open_deck();
    t.key('T');
    assert!(
        t.status_text().contains("nothing to merge"),
        "{}",
        t.status_text()
    );
    assert!(t.app.modal.is_none());
}

#[test]
fn a_grouping_that_squashes_everything_into_one_category_is_never_offered() {
    let all: Vec<String> = (0..20).map(|i| format!("Topic {i}")).collect();
    let one = format!(r#"{{"History": {}}}"#, quoted(&all));
    let one: &'static str = Box::leak(one.into_boxed_str());
    let mut t = TestApp::new(&wide(20), quiet(), vec![one]);
    t.open_deck();
    t.key('T');
    t.job();
    assert!(t.app.modal.is_none(), "no confirmation for a bad plan");
    assert!(
        t.status_text().contains("didn't suggest"),
        "{}",
        t.status_text()
    );
    assert_eq!(categories(&t).len(), 20, "nothing changed");
}

#[test]
fn questions_are_filed_again_under_the_categories_the_model_picks() {
    let mut t = TestApp::new(
        "# Deck: Bio\n\nQ: What makes ATP?\nA: m\nTags: concept:History\n\nQ: What holds DNA?\nA: n\nTags: concept:History\n",
        quiet(),
        vec!["[2, 3]"],
    );
    let deck = t.app.store.decks().unwrap().remove(0).id;
    t.app
        .store
        .add_categories(deck, &["Energy".into(), "Genetics".into()])
        .unwrap();
    t.open_deck();
    t.key('R');
    t.job();
    let counts = t.app.store.category_counts(deck).unwrap();
    assert!(counts.contains(&("Energy".to_string(), 1)), "{counts:?}");
    assert!(counts.contains(&("Genetics".to_string(), 1)), "{counts:?}");
}

#[test]
fn a_deck_with_no_categories_is_pointed_at_p_and_p_finds_them() {
    let mut t = TestApp::new(
        "# Deck: Bare\n\nQ: a?\nA: b\n",
        quiet(),
        vec![r#"["Energy","Genes","Cells"]"#],
    );
    let deck = t.app.store.decks().unwrap().remove(0).id;
    t.app
        .store
        .add_note(deck, "n.md", "x", &["Mitochondria make ATP.".to_string()])
        .unwrap();
    t.open_deck();
    t.key('T');
    assert!(
        t.status_text().contains("no categories yet"),
        "{}",
        t.status_text()
    );
    assert!(t.status_text().contains("Press P"), "{}", t.status_text());
    t.key('P');
    t.job();
    assert_eq!(categories(&t), ["Cells", "Energy", "Genes"]);
}
