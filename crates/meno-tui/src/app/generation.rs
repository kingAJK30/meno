//! Putting the model's new questions where they belong.

use meno_core::generate::Report;
use meno_core::model::ItemDraft;
use meno_core::store::{DeckId, Item, Source};

use super::run_host::{request_generation, Request};
use super::{App, Screen};
use meno_core::session::jobs::Ask;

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
        ask: Option<Ask>,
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
            (Err(e), false) => self.set_error(format!("Generation skipped: {e}")),
            (Ok(report), true) => {
                let added = self.insert_generated(deck, &report.accepted);
                if let Some(signal) = self.with_run(|run, env| run.generation_arrived(added, env)) {
                    self.settle(signal);
                }
            }
            (Ok(report), false) => {
                let added = self.insert_generated(deck, &report.accepted);
                let rejected = report.rejected.len() + report.malformed;
                self.set_status(format!("Added {} new questions to \"{deck_name}\" ({rejected} rejected by the quality gate)", added.len()));
                if matches!(self.screen, Screen::Deck(_) | Screen::Library(_)) {
                    self.refresh_current();
                }
            }
        }
    }

    /// Save accepted questions into the deck and return them as stored items.
    fn insert_generated(&mut self, deck: DeckId, accepted: &[ItemDraft]) -> Vec<Item> {
        let mut added = Vec::new();
        for draft in accepted {
            let stored = self
                .store
                .add_item(deck, draft, Source::Ai)
                .and_then(|id| self.store.item(id));
            if let Some(Some(item)) = self.report(stored) {
                added.push(item);
            }
        }
        added
    }
}
