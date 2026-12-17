//! What a run needs from the outside world. The run decides what should
//! happen; the host (the app, or a recording fake in tests) makes it so.

use crate::endless::Baseline;
use crate::model::ItemDraft;
use crate::store::{DeckId, ItemId};
use crate::study::ReviewInput;

use crate::session::jobs::Ask;

/// What the model needs to answer a question about an explanation.
#[derive(Debug, Clone)]
pub struct FollowUp {
    pub item: ItemDraft,
    pub given: String,
    pub explanation: String,
    pub question: String,
}

/// The settings a run reads. Copied in, so changing them mid-run is harmless.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunSettings {
    /// Auto-advancing runs: pause before a correct answer moves on; 0 waits for Enter.
    pub auto_advance_ms: u64,
    /// Questions to request per generation; 0 turns generation off.
    pub generation_count: usize,
    /// Ask the model about a typed answer that looks plainly wrong.
    pub second_look: bool,
    /// Write why a right answer is right, as well as what was wrong.
    pub explain_correct: bool,
}

pub trait RunEnv {
    fn settings(&self) -> RunSettings;

    /// Record a review and advance the item's memory state.
    fn record_review(&mut self, input: &ReviewInput) -> Result<(), String>;

    /// How the learner stood with an item before this session touched it.
    fn baseline(&self, item: ItemId) -> Baseline;

    /// What marking the item `correct` (or a miss, `gave_up` or not) would do to
    /// the mastery of its concepts, to show on the feedback screen.
    fn mastery_change(
        &self,
        _item: ItemId,
        _correct: bool,
        _signals: &crate::policy::Signals,
    ) -> Vec<crate::mastery::MasteryChange> {
        Vec::new()
    }

    /// Ask the model whether a close answer is acceptable. The reply comes back later.
    fn judge(&mut self, ask: Ask, item: &ItemDraft, answer: String);

    /// Ask the model why an answer was right (`correct`) or wrong, given the
    /// passage of the notes the question came from (if any). The reply comes
    /// back later, marked with the same `correct`.
    fn explain(
        &mut self,
        ask: Ask,
        item: &ItemDraft,
        answer: String,
        source: Option<String>,
        correct: bool,
    );

    /// Where a question came from, if it was written from a note.
    fn citation(&self, item: ItemId) -> Option<crate::notes::Citation>;

    /// Delete a question for good.
    fn delete_item(&mut self, item: ItemId) -> Result<(), String>;

    /// Remember a standing rule for the deck's new questions, from a critique.
    fn add_rule(&mut self, _deck: DeckId, _rule: &str) -> Result<(), String> {
        Err("Rules are not available here".into())
    }

    /// Ask the model for new questions for a deck. Returns whether a request was made.
    fn generate(&mut self, ask: Ask, deck: DeckId, misses: Vec<ItemDraft>, count: usize) -> bool;

    /// How many questions to ask the model for in this deck: 0 when this deck
    /// (or every deck) has generation turned off.
    fn generation_count_for(&self, _deck: Option<DeckId>) -> usize {
        self.settings().generation_count
    }

    /// The learner called this question unclear: remember it, and have it
    /// reworded in the background.
    fn unclear(&mut self, _item: ItemId, _draft: &ItemDraft) {}

    /// The learner asked about an explanation. The reply comes back later.
    fn follow_up(&mut self, _ask: Ask, _context: FollowUp) {}

    /// Tell the learner something (an error when `error` is set).
    fn notify(&mut self, text: String, error: bool);
}
