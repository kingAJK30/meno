//! Tests and flashcards: answering, grading, feedback, ending a session.

use meno_core::config::Config;
use meno_core::model::Kind;
use meno_core::schedule::{Rating, Scheduler};

use super::support::{quick, quiet, TestApp, GOOD};
use crate::app::{Explanation, Mark, Modal, Screen};

const DECK: &str = "# Deck: Bio\nTags: cells\n\nQ: What organelle produces ATP?\nA: Mitochondria\nWhy: Oxidative phosphorylation.\n";

/// Library -> open the only deck -> start a test.
fn start_test(t: &mut TestApp) {
    t.enter();
    assert_eq!(t.screen_name(), "deck");
    t.key('t');
    assert_eq!(t.screen_name(), "run");
}

#[test]
fn a_confident_correct_answer_is_scheduled_as_easy() {
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    start_test(&mut t);
    t.type_str("mitochondria");
    t.enter();
    assert!(t.text().contains("How sure are you?"));
    t.key('3');
    assert_eq!(t.verdict(), Some(true));
    assert!(t.text().contains("Correct"));
    t.enter();
    assert_eq!(t.screen_name(), "results");
    assert!(t.text().contains("1/1"));
    let item = t.app.store.items(1).unwrap()[0].id;
    let st = t
        .app
        .store
        .memory_state(item)
        .unwrap()
        .expect("state recorded");
    assert_eq!(st.reps, 1);
    let good = Scheduler::default().review(None, Rating::Good, st.last_review);
    assert!(
        st.due > good.due,
        "Easy schedules further out than Good would"
    );
}

#[test]
fn a_wrong_mark_can_be_overridden_and_the_stored_explanation_is_shown() {
    let mut t = TestApp::new(DECK, quick(), vec![]);
    start_test(&mut t);
    t.type_str("ribosome");
    t.enter();
    assert_eq!(t.verdict(), Some(false));
    let text = t.text();
    assert!(
        text.contains("Incorrect") && text.contains("Oxidative phosphorylation"),
        "{text}"
    );
    t.key('y'); // "I was actually right"
    t.enter();
    assert_eq!(t.app.store.session_summary(1).unwrap().correct, 1);
}

#[test]
fn a_close_call_is_judged_by_the_model() {
    let mut t = TestApp::new(DECK, quick(), vec!["CORRECT"]);
    start_test(&mut t);
    t.type_str("the mitochondria of the cell");
    t.enter();
    assert_eq!(t.feedback().mark, Mark::Judging);
    assert!(t.text().contains("Checking with the model"));
    t.enter(); // cannot advance while undecided
    assert_eq!(t.screen_name(), "run");
    t.job();
    assert_eq!(t.verdict(), Some(true));
}

#[test]
fn an_unreachable_judge_falls_back_to_marking_it_yourself() {
    let mut t = TestApp::new(DECK, quick(), vec![]); // no replies = unreachable
    start_test(&mut t);
    t.type_str("the mitochondria of the cell");
    t.enter();
    t.job();
    assert!(t.status_is_error());
    assert_eq!(t.feedback().mark, Mark::Undecided);
    assert!(t.text().contains("y / n"));
    t.key('y');
    t.enter();
    assert_eq!(t.screen_name(), "results");
}

#[test]
fn a_late_judge_reply_for_an_earlier_question_is_ignored() {
    let deck = "# Deck: D\n\nQ: first?\nA: alpha\nWhy: first\n\nQ: second?\nA: beta\nWhy: second\n";
    let mut t = TestApp::new(deck, quick(), vec!["CORRECT"]);
    t.app.cfg.study.test_length = 2;
    start_test(&mut t);
    // Make the first answer a close call, then move on before the model replies.
    let first = t.right_answer();
    t.type_str(&format!("the {first} of it"));
    t.enter();
    assert_eq!(t.feedback().mark, Mark::Judging);
    t.key('y'); // the learner decides for themselves
    t.enter();
    let second = t.prompt();
    t.type_str("wrong");
    t.enter();
    assert_eq!(t.verdict(), Some(false));
    t.job(); // the stale "CORRECT" for the first question arrives now
    assert_eq!(t.prompt(), second);
    assert_eq!(
        t.verdict(),
        Some(false),
        "it did not mark the second question"
    );
}

#[test]
fn a_wrong_choice_is_described_to_the_model_by_its_text() {
    let mut t = TestApp::new(
        "# Deck: D\n\nQ: Which is a prokaryote?\n- [ ] Yeast\n- [x] E. coli\n",
        quick(),
        vec!["Yeast is a fungus."],
    );
    start_test(&mut t);
    t.key('1');
    t.job();
    let seen = t.llm.seen.lock().unwrap();
    assert!(
        seen[0][1].content.contains("Learner's answer: Yeast"),
        "{}",
        seen[0][1].content
    );
}

#[test]
fn a_wrong_answer_without_a_stored_explanation_asks_the_model() {
    let mut t = TestApp::new(
        "# Deck: D\n\nQ: 2+2?\nA: 4\n",
        quick(),
        vec!["Because 2+2 is 4."],
    );
    start_test(&mut t);
    t.type_str("5");
    t.enter();
    assert_eq!(t.feedback().explanation, Explanation::Pending);
    assert!(t.text().contains("Asking the model to explain"));
    t.job();
    assert_eq!(
        t.feedback().explanation,
        Explanation::Ready("Because 2+2 is 4.".into())
    );
}

#[test]
fn finishing_a_test_writes_new_questions_in_the_background() {
    let gen = r#"[{"type":"short","question":"Which organelle holds DNA?","answers":["Nucleus"]}]"#;
    let mut cfg = Config::default();
    cfg.study.ask_confidence = false;
    cfg.generation.count = 1;
    let mut t = TestApp::new(DECK, cfg, vec![gen, GOOD]);
    start_test(&mut t);
    t.type_str("wrong");
    t.enter();
    assert_eq!(t.verdict(), Some(false));
    t.enter();
    assert_eq!(t.screen_name(), "results");
    assert!(matches!(&t.app.screen, Screen::Results(r) if r.generating));
    t.job();
    let items = t.app.store.items(1).unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[1].draft.prompt, "Which organelle holds DNA?");
    assert!(t.status_text().contains("Added 1 new questions"));
    assert!(matches!(&t.app.screen, Screen::Results(r) if !r.generating));
    let seen = t.llm.seen.lock().unwrap();
    assert!(
        seen[0][1].content.contains("What organelle produces ATP?"),
        "the prompt includes the missed question"
    );
}

#[test]
fn cloze_and_choice_questions_are_answerable() {
    let deck =
        "# Deck: Mixed\n\nC: Water is {{polar}} and {{bent}}.\n\nQ: Pick\n- [ ] no\n- [x] yes\n";
    let mut cfg = quick();
    cfg.study.test_length = 10;
    let mut t = TestApp::new(deck, cfg, vec![]);
    start_test(&mut t);
    // Items are shuffled; answer whichever comes first, then the other.
    for _ in 0..2 {
        if matches!(t.item().draft.kind, Kind::Cloze) {
            t.type_str("polar");
            t.enter();
            t.type_str("bent");
            t.enter();
        } else {
            t.key('2');
        }
        assert_eq!(t.verdict(), Some(true));
        t.enter();
    }
    assert_eq!(t.screen_name(), "results");
    assert!(t.text().contains("2/2"));
}

#[test]
fn escape_ends_a_test_and_keeps_the_answers_so_far() {
    let mut t = TestApp::new("# Deck: D\n\nQ: a?\nA: a\n\nQ: b?\nA: b\n", quick(), vec![]);
    start_test(&mut t);
    t.code(ratatui::crossterm::event::KeyCode::Esc); // nothing answered: straight back
    assert_eq!(t.screen_name(), "deck");
    t.key('t');
    let first = t.prompt().trim_end_matches('?').to_string();
    t.type_str(&first);
    t.enter();
    t.enter();
    t.code(ratatui::crossterm::event::KeyCode::Esc);
    assert!(matches!(t.app.modal, Some(Modal::Confirm { .. })));
    t.key('y');
    assert_eq!(t.screen_name(), "results");
    assert!(t.text().contains("1/1"));
}

#[test]
fn a_blank_answer_in_a_test_is_submitted_as_giving_up() {
    let mut t = TestApp::new(DECK, quick(), vec![]);
    start_test(&mut t);
    t.enter();
    assert_eq!(
        t.verdict(),
        Some(false),
        "outside endless mode an empty Enter is a deliberate skip"
    );
}

#[test]
fn flashcards_record_ratings_and_an_empty_queue_is_friendly() {
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    t.key('f');
    assert!(t.text().contains("Flashcards"));
    assert!(
        !t.text().contains("Mitochondria"),
        "the answer is hidden before the reveal"
    );
    t.key(' ');
    assert!(t.text().contains("Mitochondria"));
    t.key('3');
    assert_eq!(t.screen_name(), "results");
    assert_eq!(t.app.store.memory_state(1).unwrap().unwrap().reps, 1);
    t.enter();
    t.key('f');
    assert_eq!(t.screen_name(), "deck");
    assert!(t.status_text().contains("Nothing due"));
}

#[test]
fn flagging_excludes_a_question_and_deleting_asks_first() {
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    t.key('f');
    t.key(' ');
    t.key('x');
    assert!(t.app.store.item(1).unwrap().unwrap().flagged);
    t.key('3');
    t.enter();
    t.enter(); // open the deck
    t.key('d');
    assert!(matches!(t.app.modal, Some(Modal::Confirm { .. })));
    t.key('n');
    assert!(t.app.store.item(1).unwrap().is_some());
    t.key('d');
    t.key('y');
    assert!(t.app.store.item(1).unwrap().is_none());
}

#[test]
fn everything_but_the_model_features_works_with_the_server_down() {
    let mut cfg = quick();
    cfg.generation.count = 3;
    let mut t = TestApp::new("# Deck: D\n\nQ: 2+2?\nA: 4\n", cfg, vec![]); // every model call fails
    start_test(&mut t);
    t.key('4');
    t.enter();
    t.enter(); // next -> results
    assert_eq!(t.screen_name(), "results", "the test finished normally");
    assert_eq!(
        t.app.store.session_summary(1).unwrap().correct,
        1,
        "and was recorded"
    );
    t.job();
    assert!(
        t.status_is_error() && t.status_text().starts_with("Generation skipped:"),
        "{}",
        t.status_text()
    );
    assert_eq!(t.app.running_jobs(), 0, "no stuck spinner");
    assert!(matches!(&t.app.screen, Screen::Results(r) if !r.generating));
    assert_eq!(
        t.app.store.items(1).unwrap().len(),
        1,
        "the deck is unchanged"
    );
}
