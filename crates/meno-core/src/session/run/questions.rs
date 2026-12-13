//! Where a run's questions come from.

use std::collections::VecDeque;

use crate::model::ItemDraft;
use crate::store::{Item, ItemId};

use super::feed::Feed;

pub enum Questions {
    /// Asked once each, in order: tests and flashcards.
    Fixed {
        queue: VecDeque<Item>,
        total: usize,
        answered: usize,
    },
    /// Without end: the deck's questions mixed with generated ones.
    Stream(Box<Feed>),
}

impl Questions {
    pub fn fixed(items: Vec<Item>) -> Self {
        Questions::Fixed {
            total: items.len(),
            queue: items.into(),
            answered: 0,
        }
    }

    /// Answers recorded so far. The one count: a run does not keep its own.
    pub fn answered(&self) -> usize {
        match self {
            Questions::Fixed { answered, .. } => *answered,
            Questions::Stream(feed) => feed.answered(),
        }
    }

    pub(super) fn record(&mut self, item: &Item, correct: bool) {
        match self {
            Questions::Fixed { answered, .. } => *answered += 1,
            Questions::Stream(feed) => feed.record(item, correct),
        }
    }

    /// Stop (or resume) asking a question that was flagged (or unflagged).
    pub(super) fn set_excluded(&mut self, id: ItemId, excluded: bool) {
        if let Questions::Stream(feed) = self {
            feed.set_excluded(id, excluded);
        }
    }

    /// A question was edited: the copies still waiting take the new text.
    pub(super) fn replace_draft(&mut self, id: ItemId, draft: &ItemDraft) {
        match self {
            Questions::Fixed { queue, .. } => {
                for item in queue.iter_mut().filter(|i| i.id == id) {
                    item.draft = draft.clone();
                }
            }
            Questions::Stream(feed) => feed.replace_draft(id, draft),
        }
    }
}

impl Questions {
    /// The next question, if there is one now.
    pub(super) fn next_question(&mut self, env: &dyn super::env::RunEnv) -> Option<Item> {
        match self {
            Questions::Fixed { queue, .. } => queue.pop_front(),
            Questions::Stream(feed) => feed.next_question(env),
        }
    }
}
