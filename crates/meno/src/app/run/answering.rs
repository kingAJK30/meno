//! Answering a question: the answer field, confidence, grading and feedback.

use meno_core::grade::{grade_given, Given, Verdict};
use meno_core::schedule::{rating_from_test, Confidence};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{Active, Explanation, Feedback, Mark, Phase, Step};
use crate::app::{App, Screen};

impl App {
    pub(super) fn answer_key(&mut self, key: KeyEvent) {
        if key.code == KeyCode::Char('f') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.flag_while_answering();
            return;
        }
        let ask_confidence = self.cfg.study.ask_confidence;
        let Screen::Run(run) = &mut self.screen else {
            return;
        };
        let (blank, confidence_step) = (
            run.kind.blank_policy(),
            run.kind.asks_confidence() && ask_confidence,
        );
        let Phase::Active(active) = &mut run.phase else {
            return;
        };
        let Step::Answer(answer) = &mut active.step else {
            return;
        };
        let Some(given) = answer.on_key(&active.item.draft.kind, key, blank) else {
            return;
        };
        if confidence_step {
            active.step = Step::Confidence(given);
        } else {
            self.resolve(given, None);
        }
    }

    pub(super) fn confidence_key(&mut self, key: KeyEvent) {
        let confidence = match key.code {
            KeyCode::Char('1') => Some(Confidence::Low),
            KeyCode::Char('2') => Some(Confidence::Medium),
            KeyCode::Char('3') => Some(Confidence::High),
            KeyCode::Enter | KeyCode::Char(' ') => None,
            _ => return,
        };
        let Screen::Run(run) = &self.screen else {
            return;
        };
        let Phase::Active(Active {
            step: Step::Confidence(given),
            ..
        }) = &run.phase
        else {
            return;
        };
        let given = given.clone();
        self.resolve(given, confidence);
    }

    /// Grade the answer and show feedback, asking the model when it is a close call.
    fn resolve(&mut self, given: Given, confidence: Option<Confidence>) {
        self.next_token += 1;
        let token = self.next_token;
        let Screen::Run(run) = &mut self.screen else {
            return;
        };
        let Phase::Active(active) = &mut run.phase else {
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
        active.step = Step::Feedback(Feedback {
            given: given.clone(),
            confidence,
            mark,
            explanation,
            token,
            auto_at: None,
        });
        match mark {
            Mark::Judging => {
                self.running_jobs += 1;
                self.jobs.judge(
                    self.derived.llm.clone(),
                    token,
                    draft.clone(),
                    given.describe(&draft),
                );
            }
            Mark::Decided(false) => self.maybe_explain(),
            Mark::Decided(true) | Mark::Undecided => {}
        }
    }

    /// For a wrong answer with no explanation yet, ask the model for one.
    pub(in crate::app) fn maybe_explain(&mut self) {
        let llm = self.derived.llm.clone();
        let Screen::Run(run) = &mut self.screen else {
            return;
        };
        let Phase::Active(Active {
            item,
            step: Step::Feedback(fb),
        }) = &mut run.phase
        else {
            return;
        };
        if fb.mark != Mark::Decided(false) || fb.explanation != Explanation::Absent {
            return;
        }
        fb.explanation = Explanation::Pending;
        let (token, given) = (fb.token, fb.given.describe(&item.draft));
        let draft = item.draft.clone();
        self.running_jobs += 1;
        self.jobs.explain(llm, token, draft, given);
    }

    pub(super) fn feedback_key(&mut self, key: KeyEvent) {
        let ms = self.cfg.study.endless_auto_advance_ms;
        let Screen::Run(run) = &mut self.screen else {
            return;
        };
        if run.auto_advancing(ms) {
            return;
        }
        let Some(fb) = run.feedback_mut() else { return };
        match key.code {
            KeyCode::Char('y') => fb.mark = Mark::Decided(true),
            KeyCode::Char('n') => {
                fb.mark = Mark::Decided(false);
                self.maybe_explain();
            }
            KeyCode::Char('x') => self.toggle_current_flag(),
            KeyCode::Enter | KeyCode::Char(' ') if fb.verdict().is_some() => {
                self.advance_after_feedback()
            }
            _ => {}
        }
    }

    /// Record the marked answer and move to the next question.
    pub(super) fn advance_after_feedback(&mut self) {
        let Screen::Run(run) = &self.screen else {
            return;
        };
        let Phase::Active(Active {
            item,
            step: Step::Feedback(fb),
        }) = &run.phase
        else {
            return;
        };
        let Some(correct) = fb.verdict() else { return };
        let answer = Some(fb.given.describe(&item.draft));
        let rating = rating_from_test(correct, fb.confidence);
        let confidence = fb.confidence;
        self.record_answer(rating, correct, answer, confidence);
    }

    /// Ctrl-F: flag the question being answered. Where that also skips it, nothing
    /// is recorded: it is the question that is wrong, not the learner.
    fn flag_while_answering(&mut self) {
        self.toggle_current_flag();
        let skip = matches!(&self.screen, Screen::Run(r) if r.kind.skips_flagged_question() && r.item().is_some_and(|i| i.flagged));
        if skip {
            self.top_up_generation();
            self.present_next();
        }
    }
}
