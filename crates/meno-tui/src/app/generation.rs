//! Putting the model's new questions where they belong.

use meno_core::generate::Report;
use meno_core::model::ItemDraft;
use meno_core::notes::NoteId;
use meno_core::store::{DeckId, Item, ItemId, Source};

use super::{App, Screen};
use meno_core::session::jobs::Ask;
use meno_core::session::jobs::{request_generation, Request};

impl App {
    /// Ask for new questions for a deck with no study session waiting for them
    /// (from the deck screen, or when a test ends). Returns whether a request was made.
    pub(super) fn spawn_generation(
        &mut self,
        deck: DeckId,
        misses: Vec<ItemDraft>,
        count: usize,
    ) -> bool {
        let req = Request {
            deck,
            misses,
            count,
            ask: None,
        };
        match request_generation(
            &self.store,
            &mut self.jobs,
            &self.derived.llm,
            &self.cfg,
            req,
        ) {
            Ok(()) => true,
            Err(e) => {
                self.set_error(e);
                false
            }
        }
    }

    pub(super) fn on_generated(
        &mut self,
        deck: DeckId,
        deck_name: String,
        report: Result<Report, String>,
        notes: Vec<Option<NoteId>>,
        ask: Option<Ask>,
        replacing: Vec<ItemId>,
    ) {
        if let Screen::Results(r) = &mut self.screen {
            r.generating = false;
        }
        // The questions go to a session only if the very one that asked is still on screen.
        let live = ask.is_some_and(|a| matches!(&self.screen, Screen::Run(r) if r.wants(&a)));
        match (report, live) {
            (Err(e), true) => {
                self.with_run(|run, env| run.generation_failed(&e, env));
            }
            (Err(e), false) if !replacing.is_empty() => self.set_error(format!(
                "Couldn't write new questions, so your deck is unchanged. {}",
                meno_core::friendly::from_text_or_self(&e)
            )),
            (Err(e), false) => self.set_error(format!(
                "Couldn't write questions: {}",
                meno_core::friendly::from_text_or_self(&e)
            )),
            (Ok(report), true) => {
                let added = self.insert_generated(deck, &report.accepted, &notes);
                if let Some(signal) = self.with_run(|run, env| run.generation_arrived(added, env)) {
                    self.settle(signal);
                }
            }
            (Ok(report), false) => {
                if !replacing.is_empty() && report.accepted.is_empty() {
                    // Nothing to replace them with: keep what the deck has.
                    self.set_error("Couldn't write new questions, so your deck is unchanged");
                    return;
                }
                let added = self.insert_generated(deck, &report.accepted, &notes);
                if replacing.is_empty() {
                    self.set_status(format!(
                        "Added {} questions to \"{deck_name}\"",
                        added.len()
                    ));
                } else {
                    // The new ones are stored first, so a failure here loses nothing.
                    let removed = self.store.delete_unflagged_items(&replacing);
                    let removed = self.report(removed).unwrap_or(0);
                    self.set_status(format!(
                        "Rebuilt \"{deck_name}\": {removed} questions replaced with {} new ones",
                        added.len()
                    ));
                }
                if matches!(self.screen, Screen::Deck(_) | Screen::Library(_)) {
                    self.refresh_current();
                }
            }
        }
    }

    /// Save accepted questions into the deck and return them as stored items.
    fn insert_generated(
        &mut self,
        deck: DeckId,
        accepted: &[ItemDraft],
        notes: &[Option<NoteId>],
    ) -> Vec<Item> {
        let mut added = Vec::new();
        for (i, draft) in accepted.iter().enumerate() {
            let note = notes.get(i).copied().flatten();
            let stored = self.store.add_item(deck, draft, Source::Ai).and_then(|id| {
                self.store.link_item_to_note(id, note)?;
                self.store.item(id)
            });
            if let Some(Some(item)) = self.report(stored) {
                added.push(item);
            }
        }
        added
    }
}
