//! Writing new questions with the model, and putting the results where they belong.

use meno_core::generate::Report;
use meno_core::model::ItemDraft;
use meno_core::store::{DeckId, Item, Source};
use meno_core::study::SessionId;

use super::run::{Feed, Phase, Questions};
use super::run::{PAUSE_AFTER_EMPTY, PAUSE_AFTER_FAILURE};
use super::{App, Screen};
use crate::jobs::GenerateJob;

impl App {
    /// Ask the model, in the background, for `count` new questions for a deck.
    /// `session` is the endless run that wants them delivered to its stream.
    /// Returns whether a job was started.
    pub(super) fn spawn_generation(
        &mut self,
        deck: DeckId,
        misses: Vec<ItemDraft>,
        count: usize,
        session: Option<SessionId>,
    ) -> bool {
        let deck_name = self
            .store
            .decks()
            .ok()
            .and_then(|ds| ds.into_iter().find(|d| d.id == deck))
            .map(|d| d.name)
            .unwrap_or_default();
        let existing = match self.store.items(deck) {
            Ok(items) => items.into_iter().map(|i| i.draft).collect(),
            Err(e) => {
                self.set_error(e.to_string());
                return false;
            }
        };
        self.running_jobs += 1;
        self.jobs.generate(
            self.derived.llm.clone(),
            &self.cfg,
            GenerateJob {
                deck,
                deck_name,
                existing,
                misses,
                count,
                session,
            },
        );
        true
    }

    /// Run `f` on the stream feed of the run with this session id, if it is still on screen.
    fn with_feed<R>(
        &mut self,
        session: SessionId,
        f: impl FnOnce(&mut Feed, usize) -> R,
    ) -> Option<R> {
        let Screen::Run(run) = &mut self.screen else {
            return None;
        };
        if run.session != session {
            return None;
        }
        let answered = run.answered;
        match &mut run.questions {
            Questions::Stream(feed) => Some(f(feed, answered)),
            Questions::Fixed { .. } => None,
        }
    }

    pub(super) fn on_generated(
        &mut self,
        deck: DeckId,
        deck_name: String,
        report: Result<Report, String>,
        session: Option<SessionId>,
    ) {
        if let Screen::Results(r) = &mut self.screen {
            r.generating = false;
        }
        // Results only go to a stream if the very run that asked is still on screen.
        let live = session.filter(|s| {
            self.with_feed(*s, |feed, _| feed.generating = false)
                .is_some()
        });
        match (report, live) {
            (Err(e), Some(s)) => {
                self.with_feed(s, |feed, answered| {
                    feed.paused_until = answered + PAUSE_AFTER_FAILURE
                });
                self.set_error(format!(
                    "Model unavailable ({e}). Carrying on with the deck's own questions."
                ));
            }
            (Err(e), None) => self.set_error(format!("Generation skipped: {e}")),
            (Ok(report), live) => {
                let added = self.insert_generated(deck, &report.accepted);
                match live {
                    Some(s) => self.deliver_to_stream(s, added),
                    None => {
                        let rejected = report.rejected.len() + report.malformed;
                        self.set_status(format!("Added {} new questions to \"{deck_name}\" ({rejected} rejected by the quality gate)", added.len()));
                        if matches!(self.screen, Screen::Deck(_) | Screen::Library(_)) {
                            self.refresh_current();
                        }
                    }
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

    /// Silent: the questions simply start appearing in the endless run.
    fn deliver_to_stream(&mut self, session: SessionId, added: Vec<Item>) {
        let none_usable = added.is_empty();
        self.with_feed(session, |feed, answered| {
            feed.stream.push_generated(added);
            if none_usable {
                // Everything was rejected: back off rather than hammer the model.
                feed.paused_until = answered + PAUSE_AFTER_EMPTY;
            }
        });
        if matches!(&self.screen, Screen::Run(r) if matches!(r.phase, Phase::Waiting)) {
            self.present_next();
        }
        self.top_up_generation();
    }
}
