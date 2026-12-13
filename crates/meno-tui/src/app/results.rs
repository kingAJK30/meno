//! The summary shown when a study session ends.

use super::{App, Screen};
use meno_core::input::{KeyCode, KeyEvent};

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
