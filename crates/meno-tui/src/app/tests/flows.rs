//! Answering, grading, feedback and flashcards: the study sessions as a person
//! drives them.

use meno_core::input::KeyCode;
use meno_core::model::Kind;

use super::support::{quiet, TestApp};
use crate::app::{Explanation, Mark, Modal, Screen};

const DECK: &str = "# Deck: Bio\nTags: cells\n\nQ: What organelle produces ATP?\nA: Mitochondria\nWhy: Oxidative phosphorylation.\n";

/// Library -> open the only deck -> study it (endless).
fn start(t: &mut TestApp) {
    t.open_deck();
    assert_eq!(t.screen_name(), "deck");
    t.key('n');
    assert_eq!(t.screen_name(), "run");
}

#[test]
fn a_wrong_mark_can_be_overridden_and_the_model_explains_the_mistake() {
    let mut t = TestApp::new(
        DECK,
        quiet(),
        vec![
            "INCORRECT",
            "Ribosomes build proteins; the mitochondrion makes ATP.",
        ],
    );
    start(&mut t);
    t.type_str("ribosome");
    t.enter();
    assert_eq!(t.verdict(), Some(false));
    t.job();
    let text = t.text();
    assert!(
        text.contains("Incorrect")
            && text.contains("Why")
            && text.contains("Ribosomes build proteins"),
        "{text}"
    );
    assert!(
        !text.contains("Oxidative phosphorylation"),
        "the Why stored with the question is not shown: {text}"
    );
    t.key('y'); // "I was actually right"
    t.enter();
    assert_eq!(t.app.store.session_summary(1).unwrap().correct, 1);
}

#[test]
fn a_close_call_is_judged_by_the_model() {
    let mut t = TestApp::new(DECK, quiet(), vec!["CORRECT", "CORRECT"]);
    start(&mut t);
    t.type_str("the mitochondria of the cell");
    t.enter();
    assert_eq!(t.feedback().mark, Mark::Judging);
    assert!(t.text().contains("Checking with the model"));
    t.enter(); // cannot advance while undecided
    assert_eq!(t.recorded(), 0);
    t.job(); // the judge and the explainer both reply
    t.job();
    assert_eq!(t.verdict(), Some(true));
}

#[test]
fn an_unreachable_judge_falls_back_to_marking_it_yourself() {
    let mut t = TestApp::new(DECK, quiet(), vec![]); // no replies = unreachable
    start(&mut t);
    t.type_str("the mitochondria of the cell");
    t.enter();
    t.job(); // the judge and the explainer both fail
    t.job();
    assert!(t.status_is_error());
    assert_eq!(t.feedback().mark, Mark::Undecided);
    assert!(t.text().contains("y / n"));
    assert!(t.app.hint().contains("y I was right"), "{}", t.app.hint());
    t.key('y');
    t.enter();
    assert_eq!(t.recorded(), 1);
}

#[test]
fn a_late_judge_reply_for_an_earlier_question_is_ignored() {
    let deck = "# Deck: D\n\nQ: first?\nA: alpha\nWhy: first\n\nQ: second?\nA: beta\nWhy: second\n";
    let mut t = TestApp::new(deck, quiet(), vec!["CORRECT"]);
    start(&mut t);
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
        quiet(),
        vec!["Yeast is a fungus."],
    );
    start(&mut t);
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
fn a_wrong_answer_asks_the_model_what_went_wrong() {
    let mut t = TestApp::new(
        "# Deck: D\n\nQ: 2+2?\nA: 4\n",
        quiet(),
        vec!["INCORRECT", "Because 2+2 is 4."],
    );
    start(&mut t);
    t.type_str("5");
    t.enter();
    assert_eq!(t.feedback().explanation, Explanation::Pending);
    assert!(t.text().contains("Working out why"));
    t.job();
    assert_eq!(
        t.feedback().explanation,
        Explanation::Ready("Because 2+2 is 4.".into())
    );
}

#[test]
fn cloze_and_choice_questions_are_answerable() {
    let deck =
        "# Deck: Mixed\n\nC: Water is {{polar}} and {{bent}}.\n\nQ: Pick\n- [ ] no\n- [x] yes\n";
    let mut t = TestApp::new(deck, quiet(), vec![]);
    start(&mut t);
    // Answer whichever comes first, then the other.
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
    assert_eq!((t.run().answered(), t.run().correct), (2, 2));
}

#[test]
fn escape_ends_a_session_at_once_and_keeps_the_answers_so_far() {
    let mut t = TestApp::new("# Deck: D\n\nQ: a?\nA: a\n\nQ: b?\nA: b\n", quiet(), vec![]);
    start(&mut t);
    t.code(KeyCode::Esc); // nothing answered: straight back
    assert_eq!(t.screen_name(), "deck");
    t.key('n');
    let first = t.prompt().trim_end_matches('?').to_string();
    t.type_str(&first);
    t.enter();
    t.enter();
    t.code(KeyCode::Esc);
    assert_eq!(
        t.screen_name(),
        "results",
        "ending endless needs no confirmation"
    );
    assert_eq!(t.app.store.session_summary(2).unwrap().total, 1);
}

#[test]
fn flashcards_record_ratings_and_an_empty_queue_is_friendly() {
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    t.open_deck();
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
fn deleting_a_question_asks_first() {
    let mut t = TestApp::new(DECK, quiet(), vec![]);
    t.open_deck();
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
    let mut cfg = quiet();
    cfg.generation.count = 3;
    let mut t = TestApp::new("# Deck: D\n\nQ: 2+2?\nA: 4\n", cfg, vec![]); // every model call fails
    start(&mut t);
    t.job(); // the request for new questions fails
    assert!(
        t.status_is_error() && t.status_text().starts_with("Model unavailable"),
        "{}",
        t.status_text()
    );
    assert_eq!(t.app.running_jobs(), 0, "no stuck spinner");
    t.key('4');
    t.enter();
    assert_eq!(t.verdict(), Some(true));
    t.enter();
    assert_eq!(
        t.app.store.session_summary(1).unwrap().correct,
        1,
        "the study carried on and was recorded"
    );
    assert!(matches!(&t.app.screen, Screen::Run(_)));
    assert_eq!(
        t.app.store.items(1).unwrap().len(),
        1,
        "the deck is unchanged"
    );
}

#[test]
fn f_asks_about_the_explanation_and_the_reply_shows_under_it() {
    let mut t = TestApp::new(
        "# Deck: D\n\nQ: 2+2?\nA: 4\n",
        quiet(),
        vec!["Because 2+2 is 4.", "Since adding two twos makes four."],
    );
    start(&mut t);
    t.type_str("5");
    t.enter();
    t.job();
    t.key('f');
    t.type_str("but why four?");
    t.enter();
    assert_eq!(t.feedback().followups.len(), 1);
    t.job();
    assert!(
        t.text().contains("Since adding two twos makes four."),
        "{}",
        t.text()
    );
}

#[test]
fn u_marks_the_question_unclear_and_it_is_not_counted_against_you() {
    let mut t = TestApp::new(
        "# Deck: D\n\nQ: 2+2?\nA: 4\n\nQ: 3+3?\nA: 6\n",
        quiet(),
        vec!["[]"],
    );
    start(&mut t);
    let first = t.prompt();
    t.type_str("5");
    t.enter();
    t.key('u');
    assert_ne!(t.prompt(), first);
    assert_eq!(t.recorded(), 0);
    assert!(t.app.store.metas(1).unwrap().values().any(|m| m.unclear));
}

#[test]
fn t_switches_new_questions_off_for_one_deck() {
    let mut t = TestApp::new("# Deck: D\n\nQ: 2+2?\nA: 4\n", quiet(), vec![]);
    t.open_deck();
    t.key('t');
    assert_eq!(t.app.store.deck_generates(1).unwrap(), Some(false));
    t.key('t');
    assert_eq!(t.app.store.deck_generates(1).unwrap(), Some(true));
}

#[test]
fn a_plain_miss_is_checked_by_the_model_when_second_look_is_on() {
    let mut cfg = quiet();
    cfg.study.second_look = true;
    let mut t = TestApp::new(
        "# Deck: D\n\nQ: Capital of France?\nA: Paris\n",
        cfg,
        vec!["CORRECT", "CORRECT"],
    );
    start(&mut t);
    t.type_str("the french capital");
    t.enter();
    assert_eq!(t.feedback().mark, Mark::Judging);
    t.job(); // the judge and the explainer both look
    t.job();
    assert_eq!(t.verdict(), Some(true), "right, only worded differently");
}

#[test]
fn a_right_answer_gets_a_why_too() {
    let mut cfg = quiet();
    cfg.study.explain_correct = true;
    let mut t = TestApp::new(
        "# Deck: D\n\nQ: What organelle makes ATP?\nA: Mitochondria\n",
        cfg,
        vec!["Because oxidative phosphorylation happens on its inner membrane."],
    );
    start(&mut t);
    t.type_str("Mitochondria");
    t.enter();
    assert_eq!(t.verdict(), Some(true));
    assert!(t.text().contains("Working out why"), "{}", t.text());
    t.job();
    assert!(t.text().contains("Why: Because oxidative"), "{}", t.text());
}
