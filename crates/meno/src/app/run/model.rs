//! The data of a study session: what kind it is, where its questions come
//! from, and where the learner is with the current one.

use std::collections::VecDeque;
use std::time::Instant;

use meno_core::grade::Given;
use meno_core::schedule::Confidence;
use meno_core::store::{DeckId, Item};
use meno_core::study::{Mode, SessionId};

use super::answer::{AnswerState, Blank};
use super::endless::Feed;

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
    pub(super) fn review_mode(self) -> Mode {
        match self {
            RunKind::Test => Mode::Test,
            RunKind::Cards => Mode::Flashcard,
            RunKind::Endless => Mode::Endless,
        }
    }

    /// Tests ask "how sure are you?" before the result; the others stay out of the way.
    pub(super) fn asks_confidence(self) -> bool {
        self == RunKind::Test
    }

    /// A correct answer moves on by itself.
    pub(super) fn auto_advances(self) -> bool {
        self == RunKind::Endless
    }

    /// What Enter does on an empty answer.
    pub(super) fn blank_policy(self) -> Blank {
        if self == RunKind::Endless {
            Blank::Ignore
        } else {
            Blank::Submit
        }
    }

    /// Ending is the normal way out, so it needs no confirmation.
    pub(super) fn ends_without_confirm(self) -> bool {
        self == RunKind::Endless
    }

    /// Flagging the question being answered also skips it.
    pub(super) fn skips_flagged_question(self) -> bool {
        self == RunKind::Endless
    }

    /// New questions are generated from the misses when the run ends.
    pub(super) fn generates_when_finished(self) -> bool {
        self == RunKind::Test
    }

    pub(super) fn first_step(self, item: &Item) -> Step {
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
    /// Identifies this feedback so late model replies for an earlier question are ignored.
    pub token: u64,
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

/// Where a run's questions come from.
pub enum Questions {
    /// Asked once each, in order.
    Fixed { queue: VecDeque<Item>, total: usize },
    /// Without end: see `endless`.
    Stream(Box<Feed>),
}

impl Questions {
    pub(super) fn fixed(items: Vec<Item>) -> Self {
        Questions::Fixed {
            total: items.len(),
            queue: items.into(),
        }
    }

    pub(super) fn next_question(&mut self) -> Option<Item> {
        match self {
            Questions::Fixed { queue, .. } => queue.pop_front(),
            Questions::Stream(feed) => feed.stream.next_question(),
        }
    }

    pub(super) fn record(&mut self, item: &Item, correct: bool) {
        if let Questions::Stream(feed) = self {
            feed.stream.record(item, correct);
        }
    }

    /// Stop (or resume) asking a question that was flagged (or unflagged).
    pub(super) fn set_excluded(&mut self, id: meno_core::store::ItemId, excluded: bool) {
        if let Questions::Stream(feed) = self {
            if excluded {
                feed.stream.exclude(id);
            } else {
                feed.stream.include(id);
            }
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
    pub answered: usize,
    pub correct: usize,
}

impl Run {
    pub fn active(&self) -> Option<&Active> {
        match &self.phase {
            Phase::Active(a) => Some(a),
            Phase::Waiting => None,
        }
    }

    pub fn item(&self) -> Option<&Item> {
        self.active().map(|a| &a.item)
    }

    pub(super) fn feedback_mut(&mut self) -> Option<&mut Feedback> {
        match &mut self.phase {
            Phase::Active(Active {
                step: Step::Feedback(fb),
                ..
            }) => Some(fb),
            _ => None,
        }
    }

    /// Questions in a fixed run, for "3 of 20"; endless runs have no total.
    pub fn total(&self) -> Option<usize> {
        match &self.questions {
            Questions::Fixed { total, .. } => Some(*total),
            Questions::Stream(_) => None,
        }
    }

    pub fn best_streak(&self) -> Option<usize> {
        match &self.questions {
            Questions::Stream(feed) => Some(feed.stream.best_streak()),
            Questions::Fixed { .. } => None,
        }
    }

    /// A correct answer that is about to move on by itself. Keys do nothing
    /// then: people keep typing or pressing Enter through this moment, and an
    /// `n` or `x` meant for the next answer must not mark or flag this one.
    pub(super) fn auto_advancing(&self, auto_advance_ms: u64) -> bool {
        self.kind.auto_advances()
            && auto_advance_ms > 0
            && matches!(&self.phase, Phase::Active(Active { step: Step::Feedback(fb), .. }) if fb.mark == Mark::Decided(true))
    }

    pub fn hint(&self) -> String {
        let endless = self.kind == RunKind::Endless;
        let step = match &self.phase {
            Phase::Waiting => return "Esc end session".into(),
            Phase::Active(a) => &a.step,
        };
        match (step, endless) {
            (Step::Answer(_), true) => "Enter submit · Ctrl-G I don't know · Ctrl-F flag bad question · Esc end session",
            (Step::Answer(_), false) => "Enter submit · Esc end",
            (Step::Confidence(_), _) => "1 guessing · 2 fairly sure · 3 certain · Enter skip",
            (Step::Feedback(_), true) => "Enter next · y/n override · x flag · Esc end session (a correct answer moves on by itself)",
            (Step::Feedback(_), false) => "Enter next · y/n override your mark · x flag question",
            (Step::Front, _) => "Space show answer · Esc end",
            (Step::Back, _) => "1 again · 2 hard · 3 good · 4 easy · x flag · Esc end",
        }
        .into()
    }
}
