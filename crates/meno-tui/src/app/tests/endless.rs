//! Endless sessions: the stream, retries, generation, improvement, and the
//! keys that must not misfire while it flows.

use meno_core::input::KeyCode;

use super::support::{quiet, TestApp, GOOD};
use crate::app::Screen;

fn deck_text(n: usize) -> String {
    (1..=n).fold(String::from("# Deck: D\n"), |s, i| {
        s + &format!("\nQ: q{i}?\nA: a{i}\n")
    })
}

/// An endless session on a deck of `n` questions; `gen` is how many to generate at a time.
fn start(n: usize, gen: usize, replies: Vec<&'static str>) -> TestApp {
    let mut cfg = quiet();
    cfg.generation.count = gen;
    cfg.study.endless_auto_advance_ms = 5;
    let mut t = TestApp::new(&deck_text(n), cfg, replies);
    t.key('n');
    t
}

/// Delete the question on screen the way a person would: answer it, then `d` twice.
fn delete_the_question(t: &mut TestApp) {
    t.app.cfg.study.endless_auto_advance_ms = 0; // so the feedback waits for the keys
    let answer = t.right_answer();
    t.type_str(&answer);
    t.enter();
    t.key('d');
    t.key('d');
}

// ------------------------------------------------------------------ the stream

#[test]
fn it_never_ends_flows_without_friction_and_shares_the_schedule() {
    let mut t = start(2, 0, vec![]);
    assert!(t.text().contains("Endless: D"));
    for _ in 0..12 {
        t.answer(true); // far more answers than the deck has questions
    }
    assert_eq!(t.run().answered(), 12);
    assert!(!t.waiting() && !t.in_feedback(), "still asking");
    assert!(
        t.app.store.memory_state(1).unwrap().unwrap().reps >= 5,
        "every answer fed the shared schedule"
    );
    assert_eq!(t.recorded(), 12);
}

#[test]
fn a_missed_question_comes_back_until_it_is_answered_correctly() {
    let mut t = start(8, 0, vec![]);
    let missed = t.prompt();
    t.answer(false);
    for _ in 0..4 {
        t.answer(true);
    }
    assert_eq!(t.prompt(), missed, "it returns after four others");
    t.answer(true); // recovered
                    // The deck has 8 questions and 5 have been asked, so the next three are fresh. After that
                    // the deck goes round again in shuffled order, where it legitimately reappears.
    for _ in 0..3 {
        assert_ne!(t.prompt(), missed, "a fixed question is not retried");
        t.answer(true);
    }
}

#[test]
fn deleting_a_question_stops_it_coming_back_even_as_a_retry() {
    let mut t = start(3, 0, vec![]);
    let first = t.prompt();
    t.type_str("zzz");
    t.enter();
    t.key('d'); // wrong answers wait, so keys work: delete it from the feedback screen
    t.key('d');
    for _ in 0..9 {
        assert_ne!(t.prompt(), first);
        t.answer(true);
    }
}

#[test]
fn an_empty_deck_cannot_start_a_session() {
    let mut t = TestApp::new("", quiet(), vec![]);
    let empty = meno_core::model::DeckDraft {
        name: "Empty".into(),
        tags: vec![],
        items: vec![],
    };
    t.app.store.import_deck(&empty).unwrap();
    t.app.show_library(0).unwrap();
    t.key('n');
    // Nothing to study: the deck opens instead, where notes can be added.
    assert_eq!(t.screen_name(), "deck");
}

// -------------------------------------------------------------- ending and score

#[test]
fn ending_shows_improvement_rather_than_raw_accuracy() {
    let mut t = start(8, 0, vec![]);
    let fixed = t.prompt();
    t.answer(false); // miss it...
    for _ in 0..4 {
        t.answer(true);
    }
    assert_eq!(t.prompt(), fixed);
    t.answer(true); // ...then fix it
    let stuck = t.prompt();
    t.answer(false); // a second miss that is left unsolved
    t.code(KeyCode::Esc);
    let text = t.text();
    assert_eq!(t.screen_name(), "results", "{text}");
    assert!(
        text.contains("Improvement: 50%"),
        "1 of 2 missed questions fixed: {text}"
    );
    assert!(
        text.contains("you fixed 1 of the 2 questions you got wrong"),
        "{text}"
    );
    assert!(
        text.contains("Still to work on") && text.contains(&stuck),
        "{text}"
    );
    assert!(
        !text.contains("Score:"),
        "the headline is improvement: {text}"
    );
    t.enter();
    assert!(matches!(t.app.screen, Screen::Deck(_) | Screen::Library(_)));
}

#[test]
fn a_session_without_mistakes_says_so() {
    let mut t = start(3, 0, vec![]);
    for _ in 0..3 {
        t.answer(true);
    }
    t.code(KeyCode::Esc);
    assert!(t.text().contains("no mistakes to fix"), "{}", t.text());
}

#[test]
fn ending_before_answering_just_goes_back() {
    let mut t = start(3, 0, vec![]);
    t.code(KeyCode::Esc);
    assert!(!matches!(t.app.screen, Screen::Run(_) | Screen::Results(_)));
}

// ------------------------------------------------------------------- generation

#[test]
fn generated_questions_stream_in_silently_and_stay_in_the_deck() {
    let gen = r#"[
      {"type":"short","question":"Generated one?","answers":["g1"]},
      {"type":"short","question":"Generated two?","answers":["g2"]}
    ]"#;
    let mut t = start(4, 2, vec![gen, GOOD, GOOD, gen, GOOD, GOOD]);
    assert!(
        t.app.running_jobs() >= 1,
        "generation was requested the moment the session began"
    );
    t.job();
    assert_eq!(
        t.app.store.items(1).unwrap().len(),
        6,
        "kept in the deck for next time"
    );
    assert!(!t.status_is_error(), "no noise on success");
    let mut prompts = vec![];
    for _ in 0..6 {
        prompts.push(t.prompt());
        t.answer(true);
    }
    assert!(
        prompts.iter().any(|p| p.starts_with("Generated")),
        "generated questions are mixed in: {prompts:?}"
    );
    assert!(
        prompts.iter().any(|p| p.starts_with('q')),
        "alongside the deck's own: {prompts:?}"
    );
    assert!(
        t.llm.seen.lock().unwrap()[0][1].content.contains("q1?"),
        "the deck seeds generation"
    );
}

#[test]
fn nothing_on_screen_labels_a_generated_question() {
    let gen = r#"[{"type":"short","question":"Generated one?","answers":["g1"]}]"#;
    let mut t = start(3, 1, vec![gen, GOOD]);
    t.job();
    for _ in 0..4 {
        let text = t.text();
        assert!(
            !text.contains("AI-generated") && !text.contains(" AI "),
            "{text}"
        );
        t.answer(true);
    }
    t.code(KeyCode::Esc);
    t.enter();
    t.enter();
    let text = t.text();
    assert!(text.contains("Generated one?"), "{text}");
    assert!(!text.contains("(1 AI)") && !text.contains("AI "), "{text}");
}

#[test]
fn with_the_model_down_it_carries_on_and_does_not_hammer_it() {
    let mut t = start(3, 5, vec![]); // every model call fails
    t.job();
    assert!(
        t.status_is_error()
            && t.status_text()
                .contains("Carrying on with the deck's own questions"),
        "{}",
        t.status_text()
    );
    for _ in 0..8 {
        t.answer(true);
    }
    assert_eq!(
        t.llm.seen.lock().unwrap().len(),
        1,
        "no retry storm after a failure"
    );
    assert!(!t.waiting(), "the session is unaffected");
}

#[test]
fn an_empty_batch_backs_off_and_then_tries_again() {
    let gen = r#"[{"type":"short","question":"Later one?","answers":["l1"]}]"#;
    let mut t = start(3, 1, vec!["[]", gen, GOOD]);
    t.job();
    assert_eq!(
        t.llm.seen.lock().unwrap().len(),
        1,
        "backed off, not retried immediately"
    );
    for _ in 0..4 {
        t.answer(true);
    }
    assert_eq!(t.app.running_jobs(), 1, "asked again after a short pause");
    t.job();
    assert_eq!(t.app.store.items(1).unwrap().len(), 4);
}

#[test]
fn when_the_deck_runs_dry_it_waits_for_generated_questions_then_carries_on() {
    let gen = r#"[{"type":"short","question":"Fresh one?","answers":["f1"]}]"#;
    let mut t = start(1, 1, vec!["[]", gen, GOOD]);
    t.job(); // an empty batch: the run backs off
    delete_the_question(&mut t);
    assert!(t.waiting());
    assert!(t.text().contains("Writing more questions"), "{}", t.text());
    t.key('q'); // typing does nothing while waiting
    assert!(t.waiting());
    // No answer can pass while waiting, so the back-off is by time: not yet...
    t.tick(0);
    t.tick(2_000);
    assert_eq!(
        t.llm.seen.lock().unwrap().len(),
        1,
        "it has not asked again yet"
    );
    // ...and then it asks again by itself, and the reply brings the session back to life.
    t.tick(1_500);
    t.job();
    assert!(!t.waiting(), "the new question appears by itself");
    assert_eq!(t.prompt(), "Fresh one?");
}

#[test]
fn a_run_stuck_waiting_with_the_model_down_retries_slowly_and_does_not_hammer_it() {
    let mut t = start(1, 1, vec![]); // every model call fails
    t.job();
    delete_the_question(&mut t);
    assert!(t.waiting());
    for _ in 0..3 {
        t.tick(0);
        t.tick(3_100); // one retry interval
        t.job();
    }
    assert_eq!(
        t.llm.seen.lock().unwrap().len(),
        4,
        "the first request plus one per retry interval, not a storm"
    );
    assert!(t.waiting(), "and it keeps waiting without crashing");
}

#[test]
fn a_run_with_nothing_left_to_ask_and_generation_off_ends_instead_of_waiting_forever() {
    let mut t = start(1, 0, vec![]);
    delete_the_question(&mut t);
    assert_ne!(
        t.screen_name(),
        "run",
        "it finishes rather than waiting for questions that cannot come"
    );
    assert!(
        t.status_text().contains("No questions are left"),
        "{}",
        t.status_text()
    );
}

#[test]
fn a_late_reply_from_an_ended_session_does_not_feed_the_next_one() {
    let gen = r#"[{"type":"short","question":"Stale one?","answers":["s1"]}]"#;
    let mut t = start(3, 1, vec![gen, GOOD, gen, GOOD]);
    let first_session = t.run().session;
    let a_reply = t.take_job(); // A's generation finishes, but its reply is held back
    t.code(KeyCode::Esc); // end session A before the reply lands
    t.key('n'); // start session B on the same deck, which asks for its own questions
    assert_ne!(t.run().session, first_session);
    let b_reply = t.take_job();
    t.apply(a_reply); // A's reply lands while B is on screen
                      // A's question was kept in the deck, but B was given nothing it did not ask for
                      // and its own request is still outstanding.
    assert!(t.run().generating(), "B's own request is still outstanding");
    assert_eq!(t.run().generated_kept(), 0, "nothing from A leaked into B");
    assert_eq!(
        t.app.store.items(1).unwrap().len(),
        4,
        "A's question was still saved to the deck"
    );
    // B's own reply is then delivered to B as usual.
    t.apply(b_reply);
    assert_eq!(
        t.run().generated_kept(),
        1,
        "B received exactly the question it asked for"
    );
    assert!(
        t.run().generating(),
        "and, with one waiting and two wanted, asked for more"
    );
}

// ------------------------------------------------------- keys that must not misfire

const TWO: &str = "# Deck: D\n\nQ: q1?\nA: a1\n\nQ: q2?\nA: a2\n";

/// An endless session on `deck` whose correct answers pause `auto_ms` before moving on.
fn with_pause(deck: &str, auto_ms: u64) -> TestApp {
    let mut cfg = quiet();
    cfg.study.endless_auto_advance_ms = auto_ms;
    let mut t = TestApp::new(deck, cfg, vec![]);
    t.key('n');
    t
}

#[test]
fn keys_do_nothing_while_a_correct_answer_is_about_to_move_on() {
    let mut t = with_pause(TWO, 5);
    t.type_str("a1");
    t.enter();
    assert!(t.in_feedback());
    // The habitual second Enter, plus keys that would otherwise override or delete.
    for c in [
        KeyCode::Enter,
        KeyCode::Char(' '),
        KeyCode::Char('n'),
        KeyCode::Char('d'),
        KeyCode::Char('d'),
    ] {
        t.code(c);
    }
    assert_eq!(
        t.verdict(),
        Some(true),
        "`n` did not mark the correct answer wrong"
    );
    assert!(
        t.app.store.item(t.item().id).unwrap().is_some(),
        "`d` did not delete it"
    );
    assert_eq!(
        t.recorded(),
        0,
        "nothing was advanced or recorded by those keys"
    );
    t.tick(0);
    t.tick(6);
    assert_eq!(t.prompt(), "q2?", "it moved on by itself");
    assert_eq!(t.recorded(), 1);
}

#[test]
fn a_late_enter_does_not_answer_the_next_question_with_nothing() {
    let mut t = with_pause(TWO, 5);
    t.type_str("a1");
    t.enter();
    t.tick(0);
    t.tick(6); // it auto-advanced to q2 before the person's second Enter
    t.enter();
    t.enter();
    assert!(!t.in_feedback(), "still waiting for a real answer");
    assert_eq!(t.recorded(), 1, "no empty answer was recorded for q2");
    assert_eq!(t.prompt(), "q2?");
    t.type_str("a2");
    t.enter();
    assert_eq!(
        t.verdict(),
        Some(true),
        "and a real answer afterwards works"
    );
}

#[test]
fn a_wrong_answer_waits_for_enter_and_can_still_be_overridden() {
    let mut t = with_pause(TWO, 5);
    t.type_str("nope");
    t.enter();
    t.tick(0);
    t.tick(1000);
    assert_eq!(t.verdict(), Some(false), "it never auto-advances");
    t.key('y');
    assert_eq!(t.verdict(), Some(true));
}

#[test]
fn ctrl_g_is_the_deliberate_i_dont_know() {
    let mut t = with_pause(TWO, 5);
    t.ctrl('g');
    assert_eq!(
        t.verdict(),
        Some(false),
        "counted as wrong, with the answer shown"
    );
    t.enter();
    assert_eq!(t.recorded(), 1);
}

#[test]
fn an_empty_cloze_ignores_enter_and_ctrl_g_gives_up() {
    let mut t = with_pause("# Deck: D\n\nC: {{one}} and {{two}}.\n", 5);
    for _ in 0..3 {
        t.enter();
    }
    assert!(!t.in_feedback(), "nothing was submitted");
    assert_eq!(t.recorded(), 0);
    t.ctrl('g');
    assert_eq!(t.verdict(), Some(false));
}

#[test]
fn with_auto_advance_off_enter_moves_on_and_keys_work() {
    let mut t = with_pause(TWO, 0);
    t.type_str("a1");
    t.enter();
    t.key('d');
    assert!(
        t.status_text().contains("again"),
        "keys work when nothing auto-advances"
    );
    t.key('x'); // any other key cancels the delete
    t.enter();
    assert_eq!(t.prompt(), "q2?");
}

#[test]
fn the_pause_before_moving_on_is_measured_on_the_clock_it_is_given() {
    let mut t = with_pause(TWO, 700);
    t.type_str("a1");
    t.enter();
    t.tick(0);
    t.tick(699);
    assert!(t.in_feedback(), "not yet");
    t.tick(1);
    assert_eq!(t.prompt(), "q2?", "exactly when the pause is over");
}
