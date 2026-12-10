//! Study sessions: tests, flashcards and endless runs.
//!
//! All three share one loop: take the next question from the run's
//! [`Questions`], show it, record the answer, repeat. They differ only in the
//! source of questions and a few policies, which [`RunKind`] answers in one
//! place instead of being re-derived at every branch.

mod answer;
mod answering;
mod cards;
mod endless;
mod model;

use std::time::{Duration, Instant};

use chrono::Utc;
use meno_core::schedule::{Confidence, Rating};
use meno_core::store::DeckId;
use ratatui::crossterm::event::{KeyCode, KeyEvent};

use super::modals::Purpose;
use super::{App, Modal, Results, Screen};
pub use answer::AnswerState;
pub(super) use endless::{Feed, PAUSE_AFTER_EMPTY, PAUSE_AFTER_FAILURE};
pub use model::{Active, Explanation, Feedback, Mark, Phase, Questions, Run, RunKind, Step};

impl App {
    pub(in crate::app) fn start_test(&mut self, deck: DeckId, tag: Option<String>) {
        let r = self.store.test_items(
            &[deck],
            tag.as_deref(),
            self.cfg.study.test_length,
            &mut self.rng,
        );
        let Some(items) = self.report(r) else { return };
        if items.is_empty() {
            self.set_error(match tag {
                Some(t) => format!("No questions tagged \"{t}\""),
                None => "This deck has no questions to test".to_string(),
            });
            return;
        }
        let title = match &self.screen {
            Screen::Deck(dv) => format!("Test: {}", dv.deck.name),
            _ => "Test".into(),
        };
        self.begin_run(
            RunKind::Test,
            title,
            Some(deck),
            &[deck],
            Questions::fixed(items),
        );
    }

    fn begin_run(
        &mut self,
        kind: RunKind,
        title: String,
        deck_id: Option<DeckId>,
        decks: &[DeckId],
        questions: Questions,
    ) {
        let r = self
            .store
            .start_session(kind.review_mode(), decks, Utc::now());
        let Some(session) = self.report(r) else {
            return;
        };
        self.screen = Screen::Run(Box::new(Run {
            kind,
            title,
            deck_id,
            session,
            questions,
            phase: Phase::Waiting,
            answered: 0,
            correct: 0,
        }));
        self.present_next();
    }

    /// Show the next question, or finish a fixed run that has none left, or
    /// wait for an endless run's generated questions to arrive.
    pub(in crate::app) fn present_next(&mut self) {
        let Screen::Run(run) = &mut self.screen else {
            return;
        };
        let Some(item) = run.questions.next_question() else {
            match run.questions {
                Questions::Fixed { .. } => self.finish_run(),
                Questions::Stream(_) => run.phase = Phase::Waiting,
            }
            return;
        };
        if let Questions::Stream(feed) = &mut run.questions {
            feed.note_baseline(&self.store, &item);
        }
        let step = run.kind.first_step(&item);
        run.phase = Phase::Active(Active { item, step });
    }

    pub(super) fn run_key(&mut self, key: KeyEvent) {
        let Screen::Run(run) = &self.screen else {
            return;
        };
        if key.code == KeyCode::Esc {
            self.escape_run();
            return;
        }
        let Phase::Active(active) = &run.phase else {
            return;
        };
        match active.step {
            Step::Answer(_) => self.answer_key(key),
            Step::Confidence(_) => self.confidence_key(key),
            Step::Feedback(_) => self.feedback_key(key),
            Step::Front => self.front_key(key),
            Step::Back => self.card_back_key(key),
        }
    }

    fn escape_run(&mut self) {
        let Screen::Run(run) = &self.screen else {
            return;
        };
        if run.kind.ends_without_confirm() {
            self.finish_run();
        } else if run.answered == 0 {
            let deck = run.deck_id;
            self.back_to(deck);
        } else {
            self.modal = Some(Modal::Confirm {
                text: "End this session now? Answers so far are kept. (y/n)".into(),
                purpose: Purpose::EndRun,
            });
        }
    }

    /// Record the answer to the current question, then move on.
    fn record_answer(
        &mut self,
        rating: Rating,
        correct: bool,
        answer: Option<String>,
        confidence: Option<Confidence>,
    ) {
        let Screen::Run(run) = &mut self.screen else {
            return;
        };
        let Phase::Active(active) = &run.phase else {
            return;
        };
        let input = meno_core::study::ReviewInput {
            item: active.item.id,
            session: Some(run.session),
            mode: run.kind.review_mode(),
            rating,
            correct,
            answer,
            confidence,
        };
        if let Err(e) = self
            .store
            .record_review(&input, &self.derived.scheduler, Utc::now())
        {
            self.set_error(e.to_string());
            return;
        }
        let Screen::Run(run) = &mut self.screen else {
            return;
        };
        let Phase::Active(active) = &run.phase else {
            return;
        };
        run.answered += 1;
        run.correct += usize::from(correct);
        run.questions.record(&active.item, correct);
        self.top_up_generation();
        self.present_next();
    }

    /// Flag (or unflag) the question on screen and stop asking it.
    fn toggle_current_flag(&mut self) {
        let Screen::Run(run) = &mut self.screen else {
            return;
        };
        let Phase::Active(active) = &mut run.phase else {
            return;
        };
        active.item.flagged = !active.item.flagged;
        let (id, flagged) = (active.item.id, active.item.flagged);
        run.questions.set_excluded(id, flagged);
        let r = self.store.set_flagged(id, flagged);
        if self.report(r).is_some() {
            self.set_status(if flagged {
                "Flagged: this question is excluded from now on"
            } else {
                "Unflagged"
            });
        }
    }

    pub(super) fn finish_run(&mut self) {
        let Screen::Run(run) = &self.screen else {
            return;
        };
        let (session, kind, title, deck_id, answered) = (
            run.session,
            run.kind,
            run.title.clone(),
            run.deck_id,
            run.answered,
        );
        let (improvement, generated_kept) = match &run.questions {
            Questions::Stream(feed) => (
                Some(feed.stream.improvement()),
                feed.stream.generated_total(),
            ),
            Questions::Fixed { .. } => (None, 0),
        };
        let summary = self.store.finish_session(session, Utc::now());
        let missed = match &improvement {
            // Endless: what is still wrong at the end, not everything ever missed.
            Some(imp) => self.store.items_by_ids(&imp.still_wrong),
            None => self.store.missed_items(session),
        };
        let (Some(summary), Some(missed)) = (self.report(summary), self.report(missed)) else {
            self.back_to(deck_id);
            return;
        };
        if answered == 0 {
            self.back_to(deck_id);
            return;
        }
        let count = self.cfg.generation.count;
        let generating = match deck_id {
            Some(deck) if kind.generates_when_finished() && count > 0 => {
                let misses = missed.iter().map(|i| i.draft.clone()).collect();
                let started = self.spawn_generation(deck, misses, count, None);
                if started {
                    self.set_status(format!(
                        "Generating {count} new questions in the background…"
                    ));
                }
                started
            }
            _ => false,
        };
        self.screen = Screen::Results(Box::new(Results {
            title,
            kind,
            summary,
            missed,
            deck_id,
            generating,
            improvement,
            generated_kept,
        }));
    }

    /// Time passes: a correct answer in an auto-advancing run moves on by itself.
    pub(super) fn tick_run(&mut self, now: Instant) {
        let ms = self.cfg.study.endless_auto_advance_ms;
        let Screen::Run(run) = &mut self.screen else {
            return;
        };
        let auto = run.kind.auto_advances() && ms > 0;
        let Some(fb) = run.feedback_mut() else { return };
        if !auto || fb.mark != Mark::Decided(true) {
            fb.auto_at = None;
            return;
        }
        let due = *fb.auto_at.get_or_insert(now + Duration::from_millis(ms));
        if now >= due {
            self.advance_after_feedback();
        }
    }
}
