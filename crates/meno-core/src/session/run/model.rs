//! The data of a study session: what kind it is, and where the learner is
//! with the current question.

use std::time::Instant;

use crate::grade::Given;
use crate::store::Item;
use crate::study::Mode;

use super::answer::AnswerState;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RunKind {
    /// Flashcards: reveal, then rate your recall.
    Cards,
    /// An open-ended mix of the deck's questions and generated ones.
    Endless,
}

impl RunKind {
    /// How reviews from this kind of run are recorded.
    pub fn review_mode(self) -> Mode {
        match self {
            RunKind::Cards => Mode::Flashcard,
            RunKind::Endless => Mode::Endless,
        }
    }

    /// A correct answer moves on by itself.
    pub(in crate::session) fn auto_advances(self) -> bool {
        self == RunKind::Endless
    }

    /// Ending is the normal way out, so it needs no confirmation.
    pub(in crate::session) fn ends_without_confirm(self) -> bool {
        self == RunKind::Endless
    }

    pub(in crate::session) fn first_step(self, item: &Item) -> Step {
        match self {
            RunKind::Cards => Step::Front,
            RunKind::Endless => Step::Answer(AnswerState::new(&item.draft)),
        }
    }
}

/// What the learner thinks of their own answer's correctness.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mark {
    /// The model is being asked.
    Judging,
    /// Close but unclear, and nobody has decided: the learner is asked.
    Undecided,
    Decided(bool),
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Explanation {
    Absent,
    /// Being written by the model.
    Pending,
    Ready(String),
}

pub struct Feedback {
    pub given: Given,
    pub mark: Mark,
    pub explanation: Explanation,
    /// The note the question was written from, when it was written from one.
    pub source: Option<crate::notes::Citation>,
    /// Auto-advancing runs: when this correct answer moves on by itself.
    pub auto_at: Option<Instant>,
    /// Questions the learner asked about the explanation, with the replies.
    pub followups: Vec<Followup>,
    /// The fuzzy grader called this wrong; the model is asked in case it only
    /// differs in wording. If it cannot be asked, the answer stays wrong.
    pub second_look: bool,
    /// Which verdict the explanation (written or being written) is for: `true`
    /// why the answer is right, `false` what was wrong. A reply for the other
    /// verdict, or an explanation for a mark that has since changed, is not used.
    pub why_for: Option<bool>,
    /// How this answer moves the mastery of the question's concepts, once marked.
    pub mastery: Vec<crate::mastery::MasteryChange>,
}

/// A question about an explanation, and the model's reply once it is in.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Followup {
    pub question: String,
    pub answer: Option<String>,
}

impl Feedback {
    pub fn verdict(&self) -> Option<bool> {
        match self.mark {
            Mark::Decided(v) => Some(v),
            Mark::Judging | Mark::Undecided => None,
        }
    }
}

/// Where the learner is with the current question.
pub enum Step {
    Answer(AnswerState),
    Feedback(Feedback),
    /// Flashcards: question showing.
    Front,
    /// Flashcards: answer showing, awaiting a rating.
    Back,
}

pub struct Active {
    pub item: Item,
    pub step: Step,
}

// One `Phase` exists per run, not a collection of them, so the size gap between the
// variants costs nothing and boxing would only add indirection to every match.
#[allow(clippy::large_enum_variant)]
pub enum Phase {
    /// Endless: nothing ready to ask yet; waiting for generated questions.
    Waiting,
    Active(Active),
}
