//! The transitions within one question: answering, grading, feedback, and
//! flashcards' reveal-and-rate.

use crate::grade::{grade_given, Given, Verdict};
use crate::input::{KeyCode, KeyEvent};
use crate::schedule::{rating_from_answer, Rating};

use crate::model::ItemDraft;
use crate::store::ItemId;

use std::time::Instant;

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
        self.timing.answered_at = Some(Instant::now());
        self.timing.gave_up = given.is_blank();
        // An answer that does not match the reference is not always wrong: it may
        // be worded differently. So a typed answer that the fuzzy grader calls
        // wrong is also put to the model, unless nothing was typed.
        let second_look = env.settings().second_look
            && !given.is_blank()
            && !matches!(draft.kind, crate::model::Kind::Choice { .. });
        let (mark, second_look) = match grade_given(&draft, &given) {
            Verdict::Correct => (Mark::Decided(true), false),
            Verdict::Incorrect if second_look => (Mark::Judging, true),
            Verdict::Incorrect => (Mark::Decided(false), false),
            Verdict::Ambiguous => (Mark::Judging, false),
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
            followups: Vec::new(),
            second_look,
            why_for: None,
            mastery: Vec::new(),
        });
        match mark {
            Mark::Judging => {
                env.judge(ask, &draft, answer);
                // Start explaining at once: a close answer is usually wrong, and
                // waiting for the judge first doubles the wait.
                self.explain_while_judging(env);
            }
            Mark::Decided(right) => {
                self.refresh_mastery(right, env);
                self.maybe_explain(env)
            }
            Mark::Undecided => {}
        }
    }

    /// Ask the model why the marked answer is right or wrong, unless that is
    /// already written or on its way. A mark that changed makes the old
    /// explanation (for the other verdict) useless, so it is dropped.
    pub(super) fn maybe_explain(&mut self, env: &mut dyn RunEnv) {
        let explain_correct = env.settings().explain_correct;
        let Some(fb) = self.feedback_mut() else {
            return;
        };
        let Mark::Decided(right) = fb.mark else {
            return;
        };
        if right && !explain_correct {
            return;
        }
        if fb.why_for != Some(right) {
            fb.explanation = Explanation::Absent;
        }
        if fb.explanation != Explanation::Absent {
            return;
        }
        self.ask_explanation(right, env);
    }

    /// The learner or the judge settles the mark; the explanation that fits it
    /// is asked for.
    pub(super) fn decide(&mut self, right: bool, env: &mut dyn RunEnv) {
        let Some(fb) = self.feedback_mut() else {
            return;
        };
        fb.mark = Mark::Decided(right);
        self.refresh_mastery(right, env);
        self.maybe_explain(env);
    }

    /// Work out how the marked answer moves the concepts, for the feedback screen.
    fn refresh_mastery(&mut self, right: bool, env: &mut dyn RunEnv) {
        let signals = self.signals(right);
        let Phase::Active(Active {
            item,
            step: Step::Feedback(fb),
        }) = &mut self.phase
        else {
            return;
        };
        fb.mastery = env.mastery_change(item.id, right, &signals);
    }

    /// Ask the model for the explanation of the shown answer as `right` or wrong,
    /// marking it as on its way.
    fn ask_explanation(&mut self, right: bool, env: &mut dyn RunEnv) {
        let ask = self.ask_question();
        let Phase::Active(Active {
            item,
            step: Step::Feedback(fb),
        }) = &mut self.phase
        else {
            return;
        };
        fb.explanation = Explanation::Pending;
        fb.why_for = Some(right);
        let passage = fb
            .source
            .as_ref()
            .map(|c| c.excerpt.clone())
            .filter(|e| !e.is_empty());
        env.explain(
            ask,
            &item.draft,
            fb.given.describe(&item.draft),
            passage,
            right,
        );
    }

    pub(super) fn feedback_key(&mut self, key: KeyEvent, env: &mut dyn RunEnv) -> Signal {
        if self.auto_advancing(env.settings().auto_advance_ms) {
            return Signal::Continue;
        }
        let Some(fb) = self.feedback_mut() else {
            return Signal::Continue;
        };
        match key.code {
            KeyCode::Char('y') => self.decide(true, env),
            KeyCode::Char('n') => self.decide(false, env),
            KeyCode::Char('e') => return self.edit_current(),
            KeyCode::Char('u') => return self.mark_unclear(env),
            KeyCode::Char('c') if fb.verdict().is_some() => return Signal::Critique,
            KeyCode::Char('f') if matches!(fb.explanation, Explanation::Ready(_)) => {
                return Signal::Followup
            }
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
                "Delete this question for good? Delete it again to confirm (anything else cancels)"
                    .into(),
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

    /// The learner critiqued this question ("no date questions"): the note
    /// becomes a standing rule of the deck, the question is removed, and the
    /// next one is shown (a replacement is written under the new rule).
    pub fn critique(&mut self, text: &str, env: &mut dyn RunEnv) -> Signal {
        let text = text.trim();
        let Some((id, deck)) = self.item().map(|i| (i.id, i.deck_id)) else {
            return Signal::Continue;
        };
        if text.is_empty() {
            return Signal::Continue;
        }
        if let Err(e) = env.add_rule(deck, text) {
            env.notify(e, true);
            return Signal::Continue;
        }
        if let Err(e) = env.delete_item(id) {
            env.notify(e, true);
            return Signal::Continue;
        }
        self.questions.exclude(id);
        env.notify(
            "Noted: new questions will follow that rule, and this one is gone".into(),
            false,
        );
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

impl Run {
    /// The question is unclear. It is not the learner's mistake, so nothing is
    /// recorded; it is remembered, reworded in the background, and not asked
    /// again in this session.
    pub fn mark_unclear(&mut self, env: &mut dyn RunEnv) -> Signal {
        let Some((id, draft)) = self.item().map(|i| (i.id, i.draft.clone())) else {
            return Signal::Continue;
        };
        env.unclear(id, &draft);
        self.questions.exclude(id);
        env.notify(
            "Marked unclear. It will be reworded, and won't count against you.".into(),
            false,
        );
        self.top_up(env);
        self.present_next(env)
    }

    /// Ask the model a question about the explanation of a wrong answer. Only
    /// while an explanation is on screen; the reply arrives with `on_followup`.
    pub fn ask_followup(&mut self, text: &str, env: &mut dyn RunEnv) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let ask = self.ask_question();
        let Phase::Active(Active {
            item,
            step: Step::Feedback(fb),
        }) = &mut self.phase
        else {
            return;
        };
        let Explanation::Ready(why) = &fb.explanation else {
            return;
        };
        if fb.followups.last().is_some_and(|f| f.answer.is_none()) {
            return; // one at a time
        }
        let context = super::FollowUp {
            item: item.draft.clone(),
            given: fb.given.describe(&item.draft),
            explanation: why.clone(),
            question: text.to_string(),
        };
        fb.followups.push(super::Followup {
            question: text.to_string(),
            answer: None,
        });
        self.timing.followed_up = true;
        env.follow_up(ask, context);
    }

    /// The model answered the learner's question about an explanation.
    pub fn on_followup(&mut self, reply: Result<String, String>) {
        if let Some(fb) = self.feedback_mut() {
            if let Some(f) = fb.followups.iter_mut().rev().find(|f| f.answer.is_none()) {
                f.answer = Some(reply.unwrap_or_else(|e| format!("Couldn't answer that ({e}).")));
            }
        }
    }
}

impl Run {
    /// A close answer is being judged: write the explanation in the meantime.
    pub(super) fn explain_while_judging(&mut self, env: &mut dyn RunEnv) {
        let Some(fb) = self.feedback_mut() else {
            return;
        };
        if fb.mark == Mark::Judging && fb.explanation == Explanation::Absent {
            self.ask_explanation(false, env);
        }
    }
}
