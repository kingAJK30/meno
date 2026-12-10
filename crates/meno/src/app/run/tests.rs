//! The run, driven with plain values through a recording fake host: no app,
//! no database, no threads, no terminal.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use meno_core::endless::Baseline;
use meno_core::format::parse_deck;
use meno_core::grade::Verdict;
use meno_core::model::ItemDraft;
use meno_core::schedule::Rating;
use meno_core::store::{DeckId, Item, ItemId};
use meno_core::study::{Mode, ReviewInput};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::*;

// ------------------------------------------------------------------- fake host

struct FakeEnv {
    settings: RunSettings,
    reviews: Vec<ReviewInput>,
    fail_recording: bool,
    flags: Vec<(ItemId, bool)>,
    judged: Vec<(Ask, String)>,
    explained: Vec<(Ask, String)>,
    generations: Vec<(Ask, DeckId, usize)>,
    generation_works: bool,
    notes: Vec<(String, bool)>,
    baselines: HashMap<ItemId, Baseline>,
}

impl FakeEnv {
    fn new() -> Self {
        FakeEnv {
            settings: RunSettings {
                ask_confidence: false,
                auto_advance_ms: 700,
                generation_count: 0,
            },
            reviews: vec![],
            fail_recording: false,
            flags: vec![],
            judged: vec![],
            explained: vec![],
            generations: vec![],
            generation_works: true,
            notes: vec![],
            baselines: HashMap::new(),
        }
    }

    fn generating(mut self, count: usize) -> Self {
        self.settings.generation_count = count;
        self
    }
}

impl RunEnv for FakeEnv {
    fn settings(&self) -> RunSettings {
        self.settings
    }
    fn record_review(&mut self, input: &ReviewInput) -> Result<(), String> {
        if self.fail_recording {
            return Err("disk full".into());
        }
        self.reviews.push(input.clone());
        Ok(())
    }
    fn set_flagged(&mut self, item: ItemId, flagged: bool) -> Result<(), String> {
        self.flags.push((item, flagged));
        Ok(())
    }
    fn baseline(&self, item: ItemId) -> Baseline {
        self.baselines.get(&item).copied().unwrap_or_default()
    }
    fn judge(&mut self, ask: Ask, _item: &ItemDraft, answer: String) {
        self.judged.push((ask, answer));
    }
    fn explain(&mut self, ask: Ask, _item: &ItemDraft, answer: String) {
        self.explained.push((ask, answer));
    }
    fn generate(&mut self, ask: Ask, deck: DeckId, _misses: Vec<ItemDraft>, count: usize) -> bool {
        if self.generation_works {
            self.generations.push((ask, deck, count));
        }
        self.generation_works
    }
    fn notify(&mut self, text: String, error: bool) {
        self.notes.push((text, error));
    }
}

// --------------------------------------------------------------------- helpers

const SESSION: SessionId = 7;
const DECK: DeckId = 1;

/// Items from deck-file text, numbered from 1.
fn items(src: &str) -> Vec<Item> {
    parse_deck(src)
        .unwrap()
        .items
        .into_iter()
        .enumerate()
        .map(|(i, draft)| Item {
            id: i as i64 + 1,
            deck_id: DECK,
            draft,
            flagged: false,
        })
        .collect()
}

const THREE: &str =
    "# Deck: D\n\nQ: q1?\nA: a1\nWhy: w1\n\nQ: q2?\nA: a2\nWhy: w2\n\nQ: q3?\nA: a3\nWhy: w3\n";

const WORDS: &str = "# Deck: D\n\nQ: q1?\nA: alpha\nWhy: w\n\nQ: q2?\nA: beta\nWhy: w\n";

fn start(kind: RunKind, src: &str, env: &mut FakeEnv) -> Run {
    let questions = match kind {
        RunKind::Endless => {
            Questions::Stream(Box::new(Feed::new(items(src), fastrand::Rng::with_seed(1))))
        }
        _ => Questions::fixed(items(src)),
    };
    let (run, signal) = Run::start(kind, "t".into(), Some(DECK), SESSION, questions, env);
    assert_eq!(signal, Signal::Continue);
    run
}

fn key(run: &mut Run, env: &mut FakeEnv, code: KeyCode) -> Signal {
    run.on_key(KeyEvent::new(code, KeyModifiers::NONE), env)
}

fn typ(run: &mut Run, env: &mut FakeEnv, s: &str) {
    for c in s.chars() {
        key(run, env, KeyCode::Char(c));
    }
}

fn prompt(run: &Run) -> String {
    run.item()
        .expect("a question is showing")
        .draft
        .prompt
        .clone()
}

fn feedback(run: &Run) -> &Feedback {
    match &run.active().expect("active").step {
        Step::Feedback(fb) => fb,
        _ => panic!("not in feedback"),
    }
}

/// Answer the question on screen right, and (outside auto-advancing runs) move past the feedback.
fn answer_right(run: &mut Run, env: &mut FakeEnv) -> Signal {
    let n: String = prompt(run)
        .trim_start_matches('q')
        .trim_end_matches('?')
        .to_string();
    typ(run, env, &format!("a{n}"));
    key(run, env, KeyCode::Enter);
    key(run, env, KeyCode::Enter)
}

// ------------------------------------------------------------ the answer loop

#[test]
fn a_correct_answer_is_recorded_and_the_next_question_shown() {
    let mut env = FakeEnv::new();
    let mut run = start(RunKind::Test, THREE, &mut env);
    typ(&mut run, &mut env, "a1");
    key(&mut run, &mut env, KeyCode::Enter);
    assert_eq!(feedback(&run).verdict(), Some(true));
    assert!(
        env.reviews.is_empty(),
        "nothing is recorded until the learner moves on"
    );
    assert_eq!(key(&mut run, &mut env, KeyCode::Enter), Signal::Continue);
    let review = &env.reviews[0];
    assert_eq!(
        (
            review.item,
            review.session,
            review.mode,
            review.rating,
            review.correct
        ),
        (1, Some(SESSION), Mode::Test, Rating::Good, true)
    );
    assert_eq!(review.answer.as_deref(), Some("a1"));
    assert_eq!((run.answered(), run.correct), (1, 1));
    assert_eq!(prompt(&run), "q2?");
}

#[test]
fn a_fixed_run_finishes_when_the_questions_run_out() {
    let mut env = FakeEnv::new();
    let mut run = start(RunKind::Test, THREE, &mut env);
    assert_eq!(answer_right(&mut run, &mut env), Signal::Continue);
    assert_eq!(answer_right(&mut run, &mut env), Signal::Continue);
    assert_eq!(answer_right(&mut run, &mut env), Signal::Finish);
    assert_eq!(env.reviews.len(), 3);
}

#[test]
fn tests_ask_for_confidence_and_it_changes_the_rating() {
    let mut env = FakeEnv::new();
    env.settings.ask_confidence = true;
    let mut run = start(RunKind::Test, THREE, &mut env);
    typ(&mut run, &mut env, "a1");
    key(&mut run, &mut env, KeyCode::Enter);
    assert!(
        matches!(run.active().unwrap().step, Step::Confidence(_)),
        "asks before showing the result"
    );
    key(&mut run, &mut env, KeyCode::Char('3'));
    key(&mut run, &mut env, KeyCode::Enter);
    assert_eq!(env.reviews[0].rating, Rating::Easy, "certain and right");
    assert_eq!(
        env.reviews[0].confidence,
        Some(meno_core::schedule::Confidence::High)
    );
}

#[test]
fn a_failed_recording_keeps_the_learner_on_the_question_with_the_error_showing() {
    let mut env = FakeEnv::new();
    env.fail_recording = true;
    let mut run = start(RunKind::Test, THREE, &mut env);
    typ(&mut run, &mut env, "a1");
    key(&mut run, &mut env, KeyCode::Enter);
    assert_eq!(key(&mut run, &mut env, KeyCode::Enter), Signal::Continue);
    assert_eq!(env.notes, vec![("disk full".to_string(), true)]);
    assert_eq!((run.answered(), run.correct), (0, 0), "nothing counted");
    assert_eq!(prompt(&run), "q1?", "still on the same question");
    env.fail_recording = false;
    key(&mut run, &mut env, KeyCode::Enter);
    assert_eq!(prompt(&run), "q2?", "and it works once the store does");
}

#[test]
fn escape_depends_on_the_kind_and_on_whether_anything_was_answered() {
    let mut env = FakeEnv::new();
    let mut run = start(RunKind::Test, THREE, &mut env);
    assert_eq!(
        key(&mut run, &mut env, KeyCode::Esc),
        Signal::Leave,
        "nothing answered: just go back"
    );
    answer_right(&mut run, &mut env);
    assert_eq!(
        key(&mut run, &mut env, KeyCode::Esc),
        Signal::ConfirmEnd,
        "answers are at stake: check first"
    );
    let mut run = start(RunKind::Endless, THREE, &mut env);
    assert_eq!(
        key(&mut run, &mut env, KeyCode::Esc),
        Signal::Finish,
        "ending an endless run is the normal way out"
    );
}

// ------------------------------------------------------------- model replies

#[test]
fn a_close_answer_goes_to_the_judge_and_the_verdict_is_applied() {
    let mut env = FakeEnv::new();
    let mut run = start(RunKind::Test, WORDS, &mut env);
    typ(&mut run, &mut env, "the alpha of it");
    key(&mut run, &mut env, KeyCode::Enter);
    let ask = Ask::Question {
        session: SESSION,
        answered: 0,
    };
    assert_eq!(env.judged, vec![(ask, "the alpha of it".to_string())]);
    assert_eq!(feedback(&run).mark, Mark::Judging);
    assert_eq!(
        key(&mut run, &mut env, KeyCode::Enter),
        Signal::Continue,
        "cannot move on until decided"
    );
    assert!(env.reviews.is_empty());
    assert!(run.wants(&ask));
    run.on_judged(Ok(Verdict::Correct), &mut env);
    assert_eq!(feedback(&run).verdict(), Some(true));
}

#[test]
fn a_reply_is_wanted_only_by_the_question_and_session_it_was_for() {
    let mut env = FakeEnv::new();
    let mut run = start(RunKind::Test, THREE, &mut env);
    let first = Ask::Question {
        session: SESSION,
        answered: 0,
    };
    assert!(run.wants(&first));
    assert!(run.wants(&Ask::Session(SESSION)));
    assert!(!run.wants(&Ask::Session(SESSION + 1)), "another session");
    assert!(!run.wants(&Ask::Question {
        session: SESSION + 1,
        answered: 0
    }));
    answer_right(&mut run, &mut env);
    assert!(
        !run.wants(&first),
        "the learner has moved on to the next question"
    );
    assert!(
        run.wants(&Ask::Session(SESSION)),
        "but the session itself is still there"
    );
}

#[test]
fn a_verdict_arriving_after_the_learner_decided_does_not_overrule_them() {
    let mut env = FakeEnv::new();
    let mut run = start(RunKind::Test, WORDS, &mut env);
    typ(&mut run, &mut env, "the alpha of it");
    key(&mut run, &mut env, KeyCode::Enter);
    key(&mut run, &mut env, KeyCode::Char('n'));
    run.on_judged(Ok(Verdict::Correct), &mut env);
    assert_eq!(feedback(&run).verdict(), Some(false), "their call stands");
}

#[test]
fn an_unreachable_judge_hands_the_decision_to_the_learner() {
    let mut env = FakeEnv::new();
    let mut run = start(RunKind::Test, WORDS, &mut env);
    typ(&mut run, &mut env, "the alpha of it");
    key(&mut run, &mut env, KeyCode::Enter);
    run.on_judged(Err("connection refused".into()), &mut env);
    assert_eq!(feedback(&run).mark, Mark::Undecided);
    assert!(env.notes[0].1 && env.notes[0].0.contains("Mark it yourself"));
}

#[test]
fn a_wrong_answer_with_no_stored_explanation_asks_for_one_once() {
    let mut env = FakeEnv::new();
    let mut run = start(RunKind::Test, "# Deck: D\n\nQ: q1?\nA: a1\n", &mut env);
    typ(&mut run, &mut env, "nope");
    key(&mut run, &mut env, KeyCode::Enter);
    assert_eq!(env.explained.len(), 1);
    assert_eq!(feedback(&run).explanation, Explanation::Pending);
    key(&mut run, &mut env, KeyCode::Char('y'));
    key(&mut run, &mut env, KeyCode::Char('n'));
    assert_eq!(
        env.explained.len(),
        1,
        "flipping the mark does not ask twice"
    );
    run.on_explained(Ok("because".into()));
    assert_eq!(
        feedback(&run).explanation,
        Explanation::Ready("because".into())
    );
    run.on_explained(Ok("something else".into()));
    assert_eq!(
        feedback(&run).explanation,
        Explanation::Ready("because".into()),
        "only a pending request is answered"
    );
}

#[test]
fn a_stored_explanation_is_never_asked_for() {
    let mut env = FakeEnv::new();
    let mut run = start(RunKind::Test, THREE, &mut env);
    typ(&mut run, &mut env, "nope");
    key(&mut run, &mut env, KeyCode::Enter);
    assert!(env.explained.is_empty());
    assert_eq!(feedback(&run).explanation, Explanation::Ready("w1".into()));
}

// ------------------------------------------------------------------ endless

fn tick(run: &mut Run, env: &mut FakeEnv, at: Instant) -> Signal {
    run.on_tick(at, env)
}

#[test]
fn a_correct_endless_answer_moves_on_by_itself_when_the_pause_is_over() {
    let mut env = FakeEnv::new();
    let mut run = start(RunKind::Endless, THREE, &mut env);
    let t0 = Instant::now();
    typ(&mut run, &mut env, "a1");
    key(&mut run, &mut env, KeyCode::Enter);
    tick(&mut run, &mut env, t0);
    tick(&mut run, &mut env, t0 + Duration::from_millis(699));
    assert!(env.reviews.is_empty(), "not yet");
    tick(&mut run, &mut env, t0 + Duration::from_millis(700));
    assert_eq!(env.reviews.len(), 1);
    assert_eq!(env.reviews[0].mode, Mode::Endless);
    assert_eq!(prompt(&run), "q2?");
}

#[test]
fn keys_do_nothing_while_a_correct_endless_answer_is_about_to_move_on() {
    let mut env = FakeEnv::new();
    let mut run = start(RunKind::Endless, THREE, &mut env);
    typ(&mut run, &mut env, "a1");
    key(&mut run, &mut env, KeyCode::Enter);
    for c in [
        KeyCode::Enter,
        KeyCode::Char(' '),
        KeyCode::Char('n'),
        KeyCode::Char('x'),
    ] {
        key(&mut run, &mut env, c);
    }
    assert_eq!(feedback(&run).verdict(), Some(true));
    assert!(env.flags.is_empty() && env.reviews.is_empty());
    env.settings.auto_advance_ms = 0;
    key(&mut run, &mut env, KeyCode::Enter);
    assert_eq!(
        env.reviews.len(),
        1,
        "with auto-advance off, Enter moves on"
    );
}

#[test]
fn an_empty_endless_answer_is_ignored_and_ctrl_g_gives_up() {
    let mut env = FakeEnv::new();
    let mut run = start(RunKind::Endless, THREE, &mut env);
    key(&mut run, &mut env, KeyCode::Enter);
    assert!(matches!(run.active().unwrap().step, Step::Answer(_)));
    run.on_key(
        KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL),
        &mut env,
    );
    assert_eq!(feedback(&run).verdict(), Some(false));
}

#[test]
fn flagging_while_answering_skips_without_recording() {
    let mut env = FakeEnv::new();
    let mut run = start(RunKind::Endless, THREE, &mut env);
    run.on_key(
        KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL),
        &mut env,
    );
    assert_eq!(env.flags, vec![(1, true)]);
    assert!(
        env.reviews.is_empty(),
        "the broken question is not held against the learner"
    );
    assert_eq!(prompt(&run), "q2?");
}

#[test]
fn a_session_with_nothing_left_and_generation_off_finishes() {
    let mut env = FakeEnv::new();
    let mut run = start(RunKind::Endless, "# Deck: D\n\nQ: q1?\nA: a1\n", &mut env);
    let signal = run.on_key(
        KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL),
        &mut env,
    );
    assert_eq!(signal, Signal::Finish);
    assert!(env
        .notes
        .iter()
        .any(|(t, _)| t.contains("No questions are left")));
}

// ---------------------------------------------------------- the feed's policy

#[test]
fn it_asks_for_questions_at_the_start_and_only_when_the_buffer_is_low() {
    let mut env = FakeEnv::new().generating(5);
    let run = start(RunKind::Endless, THREE, &mut env);
    assert_eq!(env.generations, vec![(Ask::Session(SESSION), DECK, 5)]);
    assert!(run.generating());
}

#[test]
fn it_does_not_ask_again_while_a_request_is_out() {
    let mut env = FakeEnv::new().generating(5);
    let mut run = start(RunKind::Endless, THREE, &mut env);
    answer_right_endless(&mut run, &mut env);
    assert_eq!(env.generations.len(), 1, "one request at a time");
}

#[test]
fn delivered_questions_clear_the_request_and_join_the_stream() {
    let mut env = FakeEnv::new().generating(5);
    let mut run = start(RunKind::Endless, THREE, &mut env);
    let generated = items("# Deck: D\n\nQ: g1?\nA: ga\n\nQ: g2?\nA: gb\n");
    let generated: Vec<Item> = generated
        .into_iter()
        .map(|mut i| {
            i.id += 100;
            i
        })
        .collect();
    run.generation_arrived(generated, &mut env);
    assert_eq!(run.generated_kept(), 2);
    assert!(!run.generating(), "the request is answered");
    assert_eq!(
        env.generations.len(),
        1,
        "and two waiting meets the low-water mark, so no new request"
    );
}

#[test]
fn a_failed_request_backs_off_for_ten_answers() {
    let mut env = FakeEnv::new().generating(5);
    let mut run = start(
        RunKind::Endless,
        "# Deck: D\n\nQ: q1?\nA: a1\n\nQ: q2?\nA: a2\n",
        &mut env,
    );
    run.generation_failed("down", &mut env);
    assert!(env.notes.last().unwrap().1, "the learner is told, once");
    for _ in 0..9 {
        answer_right_endless(&mut run, &mut env);
    }
    assert_eq!(
        env.generations.len(),
        1,
        "nine answers later it has not asked again"
    );
    answer_right_endless(&mut run, &mut env);
    assert_eq!(env.generations.len(), 2, "the tenth lifts the back-off");
}

#[test]
fn an_empty_batch_backs_off_for_three_answers() {
    let mut env = FakeEnv::new().generating(5);
    let mut run = start(RunKind::Endless, THREE, &mut env);
    run.generation_arrived(vec![], &mut env);
    for _ in 0..2 {
        answer_right_endless(&mut run, &mut env);
    }
    assert_eq!(env.generations.len(), 1);
    answer_right_endless(&mut run, &mut env);
    assert_eq!(env.generations.len(), 2);
}

#[test]
fn a_run_that_cannot_issue_a_request_does_not_think_one_is_out() {
    let mut env = FakeEnv::new().generating(5);
    env.generation_works = false;
    let run = start(RunKind::Endless, THREE, &mut env);
    assert!(
        !run.generating(),
        "so it will try again, instead of waiting for a reply that cannot come"
    );
}

#[test]
fn waiting_for_questions_retries_by_the_clock_not_by_answers() {
    let mut env = FakeEnv::new().generating(5);
    let mut run = start(RunKind::Endless, "# Deck: D\n\nQ: q1?\nA: a1\n", &mut env);
    run.generation_arrived(vec![], &mut env); // nothing usable: backed off, request cleared
    run.on_key(
        KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL),
        &mut env,
    ); // flag the only question
    assert!(run.active().is_none(), "waiting for questions");
    let t0 = Instant::now();
    tick(&mut run, &mut env, t0);
    tick(&mut run, &mut env, t0 + Duration::from_millis(2_999));
    assert_eq!(env.generations.len(), 1, "not before the retry time");
    tick(&mut run, &mut env, t0 + Duration::from_millis(3_000));
    assert_eq!(
        env.generations.len(),
        2,
        "then it asks again though no answer has passed"
    );
}

#[test]
fn how_the_learner_stood_is_noted_the_first_time_a_question_appears() {
    let mut env = FakeEnv::new();
    env.baselines.insert(
        1,
        Baseline {
            was_new: false,
            was_weak: true,
        },
    );
    let mut run = start(RunKind::Endless, THREE, &mut env);
    typ(&mut run, &mut env, "a1");
    key(&mut run, &mut env, KeyCode::Enter);
    tick(&mut run, &mut env, Instant::now());
    tick(&mut run, &mut env, Instant::now() + Duration::from_secs(1));
    run.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &mut env);
    let improvement = run.improvement().unwrap();
    assert_eq!(
        improvement.strengthened, 1,
        "q1 was a weak spot and ended correct"
    );
}

// -------------------------------------------------------------------- cards

#[test]
fn flashcards_reveal_then_rate() {
    let mut env = FakeEnv::new();
    let mut run = start(RunKind::Cards, THREE, &mut env);
    assert!(matches!(run.active().unwrap().step, Step::Front));
    key(&mut run, &mut env, KeyCode::Char('3'));
    assert!(
        env.reviews.is_empty(),
        "rating before the reveal does nothing"
    );
    key(&mut run, &mut env, KeyCode::Char(' '));
    assert!(matches!(run.active().unwrap().step, Step::Back));
    key(&mut run, &mut env, KeyCode::Char('1'));
    let review = &env.reviews[0];
    assert_eq!(
        (review.mode, review.rating, review.correct),
        (Mode::Flashcard, Rating::Again, false)
    );
    assert!(review.answer.is_none());
    assert_eq!(prompt(&run), "q2?");
}

fn answer_right_endless(run: &mut Run, env: &mut FakeEnv) {
    let text = match &run.item().expect("a question").draft.kind {
        meno_core::model::Kind::Short { answers } => answers[0].clone(),
        other => panic!("unexpected {other:?}"),
    };
    typ(run, env, &text);
    key(run, env, KeyCode::Enter);
    let now = Instant::now();
    run.on_tick(now, env);
    run.on_tick(now + Duration::from_secs(1), env);
}
