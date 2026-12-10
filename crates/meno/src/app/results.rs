//! The summary shown when a study session ends.

use meno_core::endless::Improvement;
use meno_core::store::{DeckId, Item};
use meno_core::study::SessionSummary;
use ratatui::crossterm::event::{KeyCode, KeyEvent};

use super::{App, RunKind, Screen};

pub struct Results {
    pub title: String,
    pub kind: RunKind,
    pub summary: SessionSummary,
    /// What was missed, or for endless sessions what is still wrong.
    pub missed: Vec<Item>,
    pub deck_id: Option<DeckId>,
    /// New questions are still being written after this test.
    pub generating: bool,
    /// Endless sessions: how the learner improved.
    pub improvement: Option<Improvement>,
    /// Endless sessions: questions generated and kept in the deck.
    pub generated_kept: usize,
}

pub fn hint() -> String {
    "Enter continue".into()
}

impl App {
    pub(super) fn results_key(&mut self, key: KeyEvent) {
        let Screen::Results(r) = &self.screen else {
            return;
        };
        if matches!(
            key.code,
            KeyCode::Enter | KeyCode::Esc | KeyCode::Char('q' | ' ')
        ) {
            let deck = r.deck_id;
            self.back_to(deck);
        }
    }
}
