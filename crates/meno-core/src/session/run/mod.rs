//! Study sessions: flashcards and endless runs.
//!
//! A [`Run`] owns everything that happens during a session: which question is
//! showing, what a key or a tick or a model reply does to it, what gets
//! recorded and what comes next. It touches the outside world only through
//! [`RunEnv`], so it can be driven with plain values, without a terminal, a
//! database or a model. Both kinds share one loop; they differ in where
//! questions come from ([`Questions`]) and a few policies ([`RunKind`]).

mod answer;
mod env;
mod feed;
mod model;
mod questions;
mod steps;
#[cfg(test)]
mod tests;

use std::time::{Duration, Instant};

use crate::endless::Improvement;
use crate::grade::Verdict;
use crate::input::{KeyCode, KeyEvent};
use crate::schedule::Rating;
use crate::store::{DeckId, Item, ItemId};
use crate::study::{ReviewInput, SessionId};

pub use answer::AnswerState;
pub use env::{FollowUp, RunEnv, RunSettings};
pub use feed::Feed;
pub use model::{Active, Explanation, Feedback, Followup, Mark, Phase, RunKind, Step};
pub use questions::Questions;

use crate::session::jobs::Ask;

/// What the host should do after handing the run an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Continue,
    /// The session is over: nothing is left to ask, or the learner ended it.
    Finish,
    /// Nothing was answered: just go back, there is nothing to show.
    Leave,
    /// Some answers are recorded: check before ending.
    ConfirmEnd,
    /// The learner wants to edit this question: show an editor, then call
    /// `Run::item_edited` with what was saved.
    Edit(ItemId),
    /// The learner wants to ask about the explanation: show a one-line prompt,
    /// then call `Run::ask_followup` with what they typed.
    Followup,
}

/// When things happened on the current question, for the signals recorded with
/// the answer (see `policy`).
#[derive(Clone, Copy, Debug)]
struct Timing {
    shown_at: Instant,
    answered_at: Option<Instant>,
    gave_up: bool,
    followed_up: bool,
}

impl Timing {
    fn start() -> Self {
        Timing {
            shown_at: Instant::now(),
            answered_at: None,
            gave_up: false,
            followed_up: false,
        }
    }
}

pub struct Run {
    pub kind: RunKind,
    pub title: String,
    pub deck_id: Option<DeckId>,
    pub session: SessionId,
    pub questions: Questions,
    pub phase: Phase,
    pub correct: usize,
    /// `d` was pressed once on this question; a second press deletes it.
    delete_armed: bool,
    timing: Timing,
    /// The last question was an old one asked again for want of new ones.
    told_recycling: bool,
}

impl Run {
    /// Begin a session and show its first question.
    pub fn start(
        kind: RunKind,
        title: String,
        deck_id: Option<DeckId>,
        session: SessionId,
        questions: Questions,
        env: &mut dyn RunEnv,
    ) -> (Run, Signal) {
        let mut run = Run {
            kind,
            title,
            deck_id,
            session,
            questions,
            phase: Phase::Waiting,
            correct: 0,
            delete_armed: false,
            timing: Timing::start(),
            told_recycling: false,
        };
        let signal = run.present_next(env);
        run.top_up(env);
        (run, signal)
    }

    // ------------------------------------------------------------- reading

    pub fn active(&self) -> Option<&Active> {
        match &self.phase {
            Phase::Active(a) => Some(a),
            Phase::Waiting => None,
        }
    }

    /// The question on screen, if there is one.
    pub fn item(&self) -> Option<&Item> {
        self.active().map(|a| &a.item)
    }

    pub fn answered(&self) -> usize {
        self.questions.answered()
    }

    /// Questions in a fixed run, for "3 of 20"; endless runs have no total.
    pub fn total(&self) -> Option<usize> {
        match &self.questions {
            Questions::Fixed { total, .. } => Some(*total),
            Questions::Stream(_) => None,
        }
    }

    pub fn best_streak(&self) -> Option<usize> {
        self.feed().map(Feed::best_streak)
    }

    /// How an endless run went, in the terms of its score.
    pub fn improvement(&self) -> Option<Improvement> {
        self.feed().map(Feed::improvement)
    }

    /// Questions generated and kept during an endless run.
    pub fn generated_kept(&self) -> usize {
        self.feed().map_or(0, Feed::generated_total)
    }

    /// An endless run has asked the model for questions and is waiting for them.
    pub fn generating(&self) -> bool {
        self.feed().is_some_and(Feed::generating)
    }

    fn feed(&self) -> Option<&Feed> {
        match &self.questions {
            Questions::Stream(feed) => Some(feed),
            Questions::Fixed { .. } => None,
        }
    }

    /// The footer for the screen the learner is on: the few keys they need
    /// now, and `?` for the rest where typing does not use the keys. Short on
    /// purpose, so it stays on one line.
    pub fn hint(&self) -> String {
        let step = match &self.phase {
            Phase::Waiting => return "Esc end".into(),
            Phase::Active(a) => &a.step,
        };
        match step {
            Step::Answer(_) => "Enter submit · Ctrl-G don't know · Esc end",
            Step::Feedback(fb) if fb.verdict().is_none() => "y I was right · n I was wrong",
            Step::Feedback(fb) if matches!(fb.explanation, Explanation::Ready(_)) => {
                "Enter next · f ask · u unclear · e edit · ? more · Esc end"
            }
            Step::Feedback(_) => "Enter next · u unclear · e edit · d delete · ? more · Esc end",
            Step::Front => "Space show answer · ? more · Esc end",
            Step::Back => "1 again · 2 hard · 3 good · 4 easy · ? more · Esc end",
        }
        .into()
    }

    // ------------------------------------------------------------- replies

    /// Is a model reply for this `Ask` still wanted by this run?
    pub fn wants(&self, ask: &Ask) -> bool {
        match *ask {
            Ask::Session(session) => session == self.session,
            Ask::Question { session, answered } => {
                session == self.session && answered == self.answered()
            }
        }
    }

    fn ask_question(&self) -> Ask {
        Ask::Question {
            session: self.session,
            answered: self.answered(),
        }
    }

    /// The model judged a close answer. Ignored if the learner already decided.
    pub fn on_judged(&mut self, verdict: Result<Verdict, String>, env: &mut dyn RunEnv) {
        let Some(fb) = self.feedback_mut() else {
            return;
        };
        if fb.mark != Mark::Judging {
            return;
        }
        match verdict {
            Ok(Verdict::Correct) => {
                fb.mark = Mark::Decided(true);
                // It was right: an explanation of what was wrong (written
                // meanwhile) no longer fits, so say why it is right instead.
                self.maybe_explain(env);
            }
            Ok(Verdict::Incorrect | Verdict::Ambiguous) => {
                fb.mark = Mark::Decided(false);
                self.maybe_explain(env);
            }
            Err(_) if fb.second_look => {
                // Only a second look at a plain miss: without the model it is a miss.
                fb.mark = Mark::Decided(false);
                self.maybe_explain(env);
            }
            Err(e) => {
                fb.mark = Mark::Undecided;
                env.notify(
                    format!(
                        "Judge unavailable ({e}). Mark it yourself: I was right or I was wrong"
                    ),
                    true,
                );
            }
        }
    }

    /// The model explained why an answer was right (`correct`) or wrong. A reply
    /// for the other verdict, or for a mark that has since changed, is dropped.
    ///
    /// The wrong-answer explainer reads the answer too, and may find it was right
    /// after all (worded differently from the reference). Then the mark is
    /// corrected and the reason it is right is asked for, unless the learner gave
    /// no answer or has already marked it themselves.
    pub fn on_explained(
        &mut self,
        text: Result<String, String>,
        correct: bool,
        env: &mut dyn RunEnv,
    ) {
        let Some(fb) = self.feedback_mut() else {
            return;
        };
        if fb.explanation != Explanation::Pending || fb.why_for != Some(correct) {
            return;
        }
        let agrees = !correct
            && text
                .as_deref()
                .is_ok_and(crate::generate::explainer_says_correct);
        if agrees && fb.mark == Mark::Decided(false) && !fb.given.is_blank() {
            fb.mark = Mark::Decided(true);
            self.maybe_explain(env);
        } else if agrees {
            fb.explanation = Explanation::Absent;
            fb.why_for = None;
        } else {
            fb.explanation = text.map_or(Explanation::Absent, Explanation::Ready);
        }
    }

    /// The model wrote these questions for an endless run.
    pub fn generation_arrived(&mut self, items: Vec<Item>, env: &mut dyn RunEnv) -> Signal {
        if let Questions::Stream(feed) = &mut self.questions {
            feed.delivered(items);
        }
        let signal = if matches!(self.phase, Phase::Waiting) {
            self.present_next(env)
        } else {
            Signal::Continue
        };
        self.top_up(env);
        signal
    }

    /// The request for questions failed.
    pub fn generation_failed(&mut self, why: &str, env: &mut dyn RunEnv) {
        if let Questions::Stream(feed) = &mut self.questions {
            feed.failed();
        }
        env.notify(
            format!("Model unavailable ({why}). Carrying on with the deck's own questions."),
            true,
        );
    }

    // -------------------------------------------------------------- events

    pub fn on_key(&mut self, key: KeyEvent, env: &mut dyn RunEnv) -> Signal {
        if key.code == KeyCode::Esc {
            return self.escape();
        }
        if key.code != KeyCode::Char('d') {
            self.delete_armed = false;
        }
        let Phase::Active(active) = &self.phase else {
            return Signal::Continue;
        };
        match active.step {
            Step::Answer(_) => self.answer_key(key, env),
            Step::Feedback(_) => self.feedback_key(key, env),
            Step::Front => self.front_key(key),
            Step::Back => self.card_back_key(key, env),
        }
    }

    fn escape(&self) -> Signal {
        if self.kind.ends_without_confirm() {
            Signal::Finish
        } else if self.answered() == 0 {
            Signal::Leave
        } else {
            Signal::ConfirmEnd
        }
    }

    /// Time passes: a correct answer in an auto-advancing run moves on by
    /// itself, and a run that is out of questions asks the model again.
    pub fn on_tick(&mut self, now: Instant, env: &mut dyn RunEnv) -> Signal {
        let settings = env.settings();
        if matches!(self.phase, Phase::Waiting) {
            let ask = Ask::Session(self.session);
            let count = self.gen_count(env);
            if let (Questions::Stream(feed), Some(deck)) = (&mut self.questions, self.deck_id) {
                feed.retry_if_waiting(now, ask, deck, count, env);
            }
            return Signal::Continue;
        }
        let auto = self.kind.auto_advances() && settings.auto_advance_ms > 0;
        let Some(fb) = self.feedback_mut() else {
            return Signal::Continue;
        };
        // The reason it was right is part of the feedback: wait for it.
        if !auto || fb.mark != Mark::Decided(true) || fb.explanation == Explanation::Pending {
            fb.auto_at = None;
            return Signal::Continue;
        }
        let due = *fb
            .auto_at
            .get_or_insert(now + Duration::from_millis(settings.auto_advance_ms));
        if now >= due {
            self.advance_after_feedback(env)
        } else {
            Signal::Continue
        }
    }

    // ---------------------------------------------------------- moving on

    /// Show the next question, or finish a fixed run that has none left, or
    /// wait for an endless run's generated questions to arrive.
    fn present_next(&mut self, env: &mut dyn RunEnv) -> Signal {
        match self.questions.next_question(env) {
            Some(item) => {
                let step = self.kind.first_step(&item);
                self.phase = Phase::Active(Active { item, step });
                self.timing = Timing::start();
                self.say_if_recycling(env);
                Signal::Continue
            }
            None if matches!(self.questions, Questions::Fixed { .. }) => Signal::Finish,
            None if self.gen_count(env) == 0 => {
                env.notify("No questions are left to ask.".into(), false);
                Signal::Finish
            }
            None => {
                self.phase = Phase::Waiting;
                Signal::Continue
            }
        }
    }

    /// Record the answer to the current question, then move on. If recording
    /// fails the learner stays where they are, with the error showing.
    fn record_answer(
        &mut self,
        rating: Rating,
        correct: bool,
        answer: Option<String>,
        env: &mut dyn RunEnv,
    ) -> Signal {
        let signals = self.signals(correct);
        let Phase::Active(active) = &self.phase else {
            return Signal::Continue;
        };
        let input = ReviewInput {
            item: active.item.id,
            session: Some(self.session),
            mode: self.kind.review_mode(),
            rating,
            correct,
            answer,
            signals,
        };
        if let Err(e) = env.record_review(&input) {
            env.notify(e, true);
            return Signal::Continue;
        }
        self.correct += usize::from(correct);
        self.questions.record(&active.item, correct, &signals);
        self.top_up(env);
        self.present_next(env)
    }

    /// Ask for more generated questions if the run is running low.
    fn top_up(&mut self, env: &mut dyn RunEnv) {
        let count = self.gen_count(env);
        let ask = Ask::Session(self.session);
        if let (Questions::Stream(feed), Some(deck)) = (&mut self.questions, self.deck_id) {
            feed.top_up(ask, deck, count, env);
        }
    }

    /// How the answer on screen went, from the clock and what the learner did.
    fn signals(&self, correct: bool) -> crate::policy::Signals {
        let now = Instant::now();
        let t = &self.timing;
        let answer_ms = t
            .answered_at
            .map(|a| a.saturating_duration_since(t.shown_at).as_millis() as u64);
        let feedback_ms = t
            .answered_at
            .map(|a| now.saturating_duration_since(a).as_millis() as u64);
        let (viewed_why, ready) = match &self.phase {
            Phase::Active(Active {
                step: Step::Feedback(fb),
                ..
            }) => (
                matches!(fb.explanation, Explanation::Ready(_)),
                fb.verdict().is_some(),
            ),
            _ => (false, false),
        };
        let _ = (correct, ready);
        crate::policy::Signals {
            answer_ms,
            feedback_ms,
            viewed_why,
            followup: t.followed_up,
            gave_up: t.gave_up,
            unclear: false,
        }
    }

    fn gen_count(&self, env: &dyn RunEnv) -> usize {
        env.generation_count_for(self.deck_id)
    }

    /// The first time a run falls back on old questions, say so.
    fn say_if_recycling(&mut self, env: &mut dyn RunEnv) {
        let recycling = self.feed().is_some_and(Feed::recycling);
        if recycling && !self.told_recycling {
            self.told_recycling = true;
            let why = if self.gen_count(env) == 0 {
                "No new questions are left, so going back over earlier ones."
            } else {
                "No new questions yet, so going back over earlier ones."
            };
            env.notify(why.into(), false);
        } else if !recycling {
            self.told_recycling = false;
        }
    }

    fn feedback_mut(&mut self) -> Option<&mut Feedback> {
        match &mut self.phase {
            Phase::Active(Active {
                step: Step::Feedback(fb),
                ..
            }) => Some(fb),
            _ => None,
        }
    }

    /// A correct answer that is about to move on by itself. Keys do nothing
    /// then: people keep typing or pressing Enter through this moment, and an
    /// `n` or `d` meant for the next answer must not mark or delete this one.
    fn auto_advancing(&self, auto_advance_ms: u64) -> bool {
        self.kind.auto_advances()
            && auto_advance_ms > 0
            && matches!(&self.phase, Phase::Active(Active { step: Step::Feedback(fb), .. }) if fb.mark == Mark::Decided(true))
    }
}
