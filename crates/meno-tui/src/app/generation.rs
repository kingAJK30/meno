//! Putting the model's new questions where they belong.

use meno_core::model::ItemDraft;
use meno_core::session::settle::{settle, Delivery, Generation};
use meno_core::store::DeckId;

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
        self.with_desk(|desk| desk.generate(None, deck, misses, count))
    }

    pub(super) fn on_generated(&mut self, done: Generation, ask: Option<Ask>) {
        // The questions go to a session only if the very one that asked is still on screen.
        let live = ask.is_some_and(|a| matches!(&self.screen, Screen::Run(r) if r.wants(&a)));
        let settled = settle(&mut self.store, done, live);
        match settled.outcome {
            Delivery::ForRun(added) => {
                if let Some(signal) = self.with_run(|run, env| run.generation_arrived(added, env)) {
                    self.settle(signal);
                }
            }
            Delivery::RunFailed(e) => {
                self.with_run(|run, env| run.generation_failed(&e, env));
            }
            Delivery::Told {
                message,
                error: true,
            } => self.set_error(message),
            Delivery::Told { message, .. } => {
                self.set_status(message);
                if matches!(self.screen, Screen::Deck(_) | Screen::Library(_)) {
                    self.refresh_current();
                }
            }
        }
        if settled.save_failed {
            self.set_error(meno_core::friendly::SAVE_FAILED);
        }
    }
}
