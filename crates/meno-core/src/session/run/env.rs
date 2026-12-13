//! What a run needs from the outside world. The run decides what should
//! happen; the host (the app, or a recording fake in tests) makes it so.

use crate::endless::Baseline;
use crate::model::ItemDraft;
use crate::store::{DeckId, ItemId};
use crate::study::ReviewInput;

use crate::session::jobs::Ask;

/// The settings a run reads. Copied in, so changing them mid-run is harmless.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunSettings {
    /// Auto-advancing runs: pause before a correct answer moves on; 0 waits for Enter.
    pub auto_advance_ms: u64,
    /// Questions to request per generation; 0 turns generation off.
    pub generation_count: usize,
}

pub trait RunEnv {
    fn settings(&self) -> RunSettings;

    /// Record a review and advance the item's memory state.
    fn record_review(&mut self, input: &ReviewInput) -> Result<(), String>;

    /// How the learner stood with an item before this session touched it.
    fn baseline(&self, item: ItemId) -> Baseline;

    /// Ask the model whether a close answer is acceptable. The reply comes back later.
    fn judge(&mut self, ask: Ask, item: &ItemDraft, answer: String);

    /// Ask the model why an answer was wrong, given the passage of the notes the
    /// question came from (if any). The reply comes back later.
    fn explain(&mut self, ask: Ask, item: &ItemDraft, answer: String, source: Option<String>);

    /// Where a question came from, if it was written from a note.
    fn citation(&self, item: ItemId) -> Option<crate::notes::Citation>;

    /// Delete a question for good.
    fn delete_item(&mut self, item: ItemId) -> Result<(), String>;

    /// Ask the model for new questions for a deck. Returns whether a request was made.
    fn generate(&mut self, ask: Ask, deck: DeckId, misses: Vec<ItemDraft>, count: usize) -> bool;

    /// Tell the learner something (an error when `error` is set).
    fn notify(&mut self, text: String, error: bool);
}
