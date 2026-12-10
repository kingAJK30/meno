//! The statistics screen.

use chrono::Utc;
use ratatui::crossterm::event::{KeyCode, KeyEvent};

use super::{App, Screen};

pub fn hint() -> String {
    "Esc back".into()
}

impl App {
    pub(super) fn open_stats(&mut self) {
        let offset = chrono::Local::now().offset().local_minus_utc();
        let r = self.store.stats(Utc::now(), offset);
        if let Some(stats) = self.report(r) {
            self.screen = Screen::Stats(Box::new(stats));
        }
    }

    pub(super) fn stats_key(&mut self, key: KeyEvent) {
        if matches!(key.code, KeyCode::Esc | KeyCode::Char('q') | KeyCode::Enter) {
            let r = self.show_library(0);
            self.report(r);
        }
    }
}
