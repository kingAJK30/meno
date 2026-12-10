//! The transitions within one question: answering, confidence, grading,
//! feedback, and flashcards' reveal-and-rate.

use meno_core::grade::{grade_given, Given, Verdict};
use meno_core::schedule::{rating_from_test, Confidence, Rating};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{Active, Explanation, Feedback, Mark, Phase, Run, RunEnv, Signal, Step};

impl Run {
    pub(super) fn answer_key(&mut self, key: KeyEvent, env: &mut dyn RunEnv) -> Signal {
        if key.code == KeyCode::Char('f') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return self.flag_while_answering(env);
        }
        let blank = self.kind.blank_policy();
        let confidence_step = self.kind.asks_confidence() && env.settings().ask_confidence;
        let Phase::Active(active) = &mut self.phase else {
            return Signal::Continue;
        };
        let Step::Answer(answer) = &mut active.step else {
            return Signal::Continue;
        };
        let Some(given) = answer.on_key(&active.item.draft.kind, key, blank) else {
            return Signal::Continue;
        };
        if confidence_step {
            active.step = Step::Confidence(given);
        } else {
            self.resolve(given, None, env);
        }
        Signal::Continue
    }

    pub(super) fn confidence_key(&mut self, key: KeyEvent, env: &mut dyn RunEnv) -> Signal {
        let confidence = match key.code {
            KeyCode::Char('1') => Some(Confidence::Low),
            KeyCode::Char('2') => Some(Confidence::Medium),
            KeyCode::Char('3') => Some(Confidence::High),
            KeyCode::Enter | KeyCode::Char(' ') => None,
            _ => return Signal::Continue,
        };
        let Phase::Active(Active {
            step: Step::Confidence(given),
            ..
        }) = &self.phase
        else {
            return Signal::Continue;
        };
        let given = given.clone();
        self.resolve(given, confidence, env);
        Signal::Continue
    }

    /// Grade the answer and show feedback, asking the model when it is a close call.
    fn resolve(&mut self, given: Given, confidence: Option<Confidence>, env: &mut dyn RunEnv) {
        let ask = self.ask_question();
        let Phase::Active(active) = &mut self.phase else {
            return;
        };
        let draft = active.item.draft.clone();
        let mark = match grade_given(&draft, &given) {
            Verdict::Correct => Mark::Decided(true),
            Verdict::Incorrect => Mark::Decided(false),
            Verdict::Ambiguous => Mark::Judging,
        };
        let explanation = draft
            .explanation
            .clone()
            .map_or(Explanation::Absent, Explanation::Ready);
        let answer = given.describe(&draft);
        active.step = Step::Feedback(Feedback {
            given,
            confidence,
            mark,
            explanation,
            auto_at: None,
        });
        match mark {
            Mark::Judging => env.judge(ask, &draft, answer),
            Mark::Decided(false) => self.maybe_explain(env),
            Mark::Decided(true) | Mark::Undecided => {}
        }
    }

    /// For a wrong answer with no explanation yet, ask the model for one.
    pub(super) fn maybe_explain(&mut self, env: &mut dyn RunEnv) {
        let ask = self.ask_question();
        let Phase::Active(Active {
            item,
            step: Step::Feedback(fb),
        }) = &mut self.phase
        else {
            return;
        };
        if fb.mark != Mark::Decided(false) || fb.explanation != Explanation::Absent {
            return;
        }
        fb.explanation = Explanation::Pending;
        env.explain(ask, &item.draft, fb.given.describe(&item.draft));
    }

    pub(super) fn feedback_key(&mut self, key: KeyEvent, env: &mut dyn RunEnv) -> Signal {
        if self.auto_advancing(env.settings().auto_advance_ms) {
            return Signal::Continue;
        }
        let Some(fb) = self.feedback_mut() else {
            return Signal::Continue;
        };
        match key.code {
            KeyCode::Char('y') => fb.mark = Mark::Decided(true),
            KeyCode::Char('n') => {
                fb.mark = Mark::Decided(false);
                self.maybe_explain(env);
            }
            KeyCode::Char('x') => self.toggle_current_flag(env),
            KeyCode::Enter | KeyCode::Char(' ') if fb.verdict().is_some() => {
                return self.advance_after_feedback(env)
            }
            _ => {}
        }
        Signal::Continue
    }

    /// Record the marked answer and move to the next question.
    pub(super) fn advance_after_feedback(&mut self, env: &mut dyn RunEnv) -> Signal {
        let Phase::Active(Active {
            item,
            step: Step::Feedback(fb),
        }) = &self.phase
        else {
            return Signal::Continue;
        };
        let Some(correct) = fb.verdict() else {
            return Signal::Continue;
        };
        let answer = Some(fb.given.describe(&item.draft));
        let (rating, confidence) = (rating_from_test(correct, fb.confidence), fb.confidence);
        self.record_answer(rating, correct, answer, confidence, env)
    }

    /// Ctrl-F: flag the question being answered. Where that also skips it, nothing
    /// is recorded: it is the question that is wrong, not the learner.
    fn flag_while_answering(&mut self, env: &mut dyn RunEnv) -> Signal {
        self.toggle_current_flag(env);
        let skip = self.kind.skips_flagged_question() && self.item().is_some_and(|i| i.flagged);
        if !skip {
            return Signal::Continue;
        }
        self.top_up(env);
        self.present_next(env)
    }

    /// Flag (or unflag) the question on screen and stop asking it.
    pub(super) fn toggle_current_flag(&mut self, env: &mut dyn RunEnv) {
        let Phase::Active(active) = &mut self.phase else {
            return;
        };
        active.item.flagged = !active.item.flagged;
        let (id, flagged) = (active.item.id, active.item.flagged);
        self.questions.set_excluded(id, flagged);
        match env.set_flagged(id, flagged) {
            Ok(()) => env.notify(
                if flagged {
                    "Flagged: this question is excluded from now on"
                } else {
                    "Unflagged"
                }
                .into(),
                false,
            ),
            Err(e) => env.notify(e, true),
        }
    }

    pub(super) fn front_key(&mut self, key: KeyEvent) -> Signal {
        if matches!(key.code, KeyCode::Enter | KeyCode::Char(' ')) {
            if let Phase::Active(Active { step, .. }) = &mut self.phase {
                *step = Step::Back;
            }
        }
        Signal::Continue
    }

    pub(super) fn card_back_key(&mut self, key: KeyEvent, env: &mut dyn RunEnv) -> Signal {
        let rating = match key.code {
            KeyCode::Char('1') => Rating::Again,
            KeyCode::Char('2') => Rating::Hard,
            KeyCode::Char('3') | KeyCode::Enter | KeyCode::Char(' ') => Rating::Good,
            KeyCode::Char('4') => Rating::Easy,
            KeyCode::Char('x') => {
                self.toggle_current_flag(env);
                return Signal::Continue;
            }
            _ => return Signal::Continue,
        };
        self.record_answer(rating, rating != Rating::Again, None, None, env)
    }
}
