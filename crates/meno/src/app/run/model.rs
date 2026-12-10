//! The data of a study session: what kind it is, and where the learner is
//! with the current question.

use std::time::Instant;

use meno_core::grade::Given;
use meno_core::schedule::Confidence;
use meno_core::store::Item;
use meno_core::study::Mode;

use super::answer::{AnswerState, Blank};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RunKind {
    /// A scored test over a fixed set of questions.
    Test,
    /// Flashcards: reveal, then rate your recall.
    Cards,
    /// An open-ended mix of the deck's questions and generated ones.
    Endless,
}

impl RunKind {
    /// How reviews from this kind of run are recorded.
    pub(in crate::app) fn review_mode(self) -> Mode {
        match self {
            RunKind::Test => Mode::Test,
            RunKind::Cards => Mode::Flashcard,
            RunKind::Endless => Mode::Endless,
        }
    }

    /// Tests ask "how sure are you?" before the result; the others stay out of the way.
    pub(in crate::app) fn asks_confidence(self) -> bool {
        self == RunKind::Test
    }

    /// A correct answer moves on by itself.
    pub(in crate::app) fn auto_advances(self) -> bool {
        self == RunKind::Endless
    }

    /// What Enter does on an empty answer.
    pub(in crate::app) fn blank_policy(self) -> Blank {
        if self == RunKind::Endless {
            Blank::Ignore
        } else {
            Blank::Submit
        }
    }

    /// Ending is the normal way out, so it needs no confirmation.
    pub(in crate::app) fn ends_without_confirm(self) -> bool {
        self == RunKind::Endless
    }

    /// Flagging the question being answered also skips it.
    pub(in crate::app) fn skips_flagged_question(self) -> bool {
        self == RunKind::Endless
    }

    /// New questions are generated from the misses when the run ends.
    pub(in crate::app) fn generates_when_finished(self) -> bool {
        self == RunKind::Test
    }

    pub(in crate::app) fn first_step(self, item: &Item) -> Step {
        match self {
            RunKind::Cards => Step::Front,
            RunKind::Test | RunKind::Endless => Step::Answer(AnswerState::new(&item.draft)),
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
    pub confidence: Option<Confidence>,
    pub mark: Mark,
    pub explanation: Explanation,
    /// Auto-advancing runs: when this correct answer moves on by itself.
    pub auto_at: Option<Instant>,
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
    /// Tests: rating confidence in the answer just given.
    Confidence(Given),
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
