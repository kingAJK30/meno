//! The transitions within one question: answering, grading, feedback, and
//! flashcards' reveal-and-rate.

use crate::grade::{grade_given, Given, Verdict};
use crate::input::{KeyCode, KeyEvent};
use crate::schedule::{rating_from_answer, Rating};

use crate::model::ItemDraft;
use crate::store::ItemId;

use super::{Active, Explanation, Feedback, Mark, Phase, Run, RunEnv, Signal, Step};

impl Run {
    pub(super) fn answer_key(&mut self, key: KeyEvent, env: &mut dyn RunEnv) -> Signal {
        let Phase::Active(active) = &mut self.phase else {
            return Signal::Continue;
        };
        let Step::Answer(answer) = &mut active.step else {
            return Signal::Continue;
        };
        let Some(given) = answer.on_key(&active.item.draft.kind, key) else {
            return Signal::Continue;
        };
        self.resolve(given, env);
        Signal::Continue
    }

    /// Grade the answer and show feedback, asking the model when it is a close call.
    fn resolve(&mut self, given: Given, env: &mut dyn RunEnv) {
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
        // Why an answer is wrong is written for that answer, only when it is
        // wrong; nothing stored with the question is shown here.
        let source = env.citation(active.item.id);
        let answer = given.describe(&draft);
        active.step = Step::Feedback(Feedback {
            given,
            mark,
            explanation: Explanation::Absent,
            source,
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
        let passage = fb
            .source
            .as_ref()
            .map(|c| c.excerpt.clone())
            .filter(|e| !e.is_empty());
        env.explain(ask, &item.draft, fb.given.describe(&item.draft), passage);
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
            KeyCode::Char('e') => return self.edit_current(),
            KeyCode::Char('d') => return self.delete_current(env),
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
        self.record_answer(rating_from_answer(correct), correct, answer, env)
    }

    /// `e`: the learner wants to edit the question on screen. The host shows
    /// its editor and hands the saved text back with [`Run::item_edited`].
    pub(super) fn edit_current(&mut self) -> Signal {
        self.item().map_or(Signal::Continue, |i| Signal::Edit(i.id))
    }

    /// The question `id` was edited and saved: the copy on screen and every copy
    /// still waiting to be asked take the new text.
    pub fn item_edited(&mut self, id: ItemId, draft: ItemDraft) {
        if let Phase::Active(active) = &mut self.phase {
            if active.item.id == id {
                active.item.draft = draft.clone();
            }
        }
        self.questions.replace_draft(id, &draft);
    }

    /// `d`: delete the question on screen. It takes two presses, so one slip of
    /// the finger does not lose a question for good. Nothing is recorded: it is
    /// the question that was wrong, not the learner.
    pub(super) fn delete_current(&mut self, env: &mut dyn RunEnv) -> Signal {
        let Some(id) = self.item().map(|i| i.id) else {
            return Signal::Continue;
        };
        if !self.delete_armed {
            self.delete_armed = true;
            env.notify(
                "Delete this question for good? Choose delete again to confirm (anything else cancels)".into(),
                false,
            );
            return Signal::Continue;
        }
        self.delete_armed = false;
        if let Err(e) = env.delete_item(id) {
            env.notify(e, true);
            return Signal::Continue;
        }
        self.questions.exclude(id);
        env.notify("Question deleted".into(), false);
        self.top_up(env);
        self.present_next(env)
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
            KeyCode::Char('e') => return self.edit_current(),
            KeyCode::Char('d') => return self.delete_current(env),
            _ => return Signal::Continue,
        };
        self.record_answer(rating, rating != Rating::Again, None, env)
    }
}
