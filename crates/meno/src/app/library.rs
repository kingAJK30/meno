//! The deck library: the screen you start on.

use chrono::Utc;
use meno_core::store::{DeckId, DeckSummary};
use meno_core::study::DeckProgress;
use ratatui::crossterm::event::{KeyCode, KeyEvent};

use super::{App, Modal, Screen};
use crate::picker::FilePicker;

pub struct DeckRow {
    pub deck: DeckSummary,
    pub progress: DeckProgress,
}

#[derive(Default)]
pub struct Library {
    pub rows: Vec<DeckRow>,
    pub sel: usize,
}

pub fn hint() -> String {
    "Enter open · n endless · f cards · F all decks · i import · S stats · s settings · D delete · ? help · q quit".into()
}

impl App {
    pub(super) fn show_library(&mut self, sel: usize) -> anyhow::Result<()> {
        let now = Utc::now();
        let mut rows = Vec::new();
        for deck in self.store.decks()? {
            let progress = self.store.deck_progress(deck.id, now)?;
            rows.push(DeckRow { deck, progress });
        }
        let sel = sel.min(rows.len().saturating_sub(1));
        self.screen = Screen::Library(Library { rows, sel });
        Ok(())
    }

    pub(super) fn library_key(&mut self, key: KeyEvent) {
        let Screen::Library(lib) = &mut self.screen else {
            return;
        };
        let n = lib.rows.len();
        let selected = lib
            .rows
            .get(lib.sel)
            .map(|r| (r.deck.id, r.deck.name.clone()));
        match (key.code, selected) {
            (KeyCode::Char('q') | KeyCode::Esc, _) => self.quit = true,
            (KeyCode::Down | KeyCode::Char('j'), _) if n > 0 => lib.sel = (lib.sel + 1) % n,
            (KeyCode::Up | KeyCode::Char('k'), _) if n > 0 => lib.sel = (lib.sel + n - 1) % n,
            (KeyCode::Enter | KeyCode::Char('l'), Some((id, _))) => {
                let r = self.show_deck(id, 0);
                self.report(r);
            }
            (KeyCode::Char('f'), Some((id, name))) => self.start_cards(vec![id], name),
            (KeyCode::Char('n'), Some((id, _))) => self.start_endless(id),
            (KeyCode::Char('F'), _) => {
                let ids: Vec<DeckId> = lib.rows.iter().map(|r| r.deck.id).collect();
                self.start_cards(ids, "All decks (interleaved)".into());
            }
            (KeyCode::Char('i'), _) => {
                self.modal = Some(Modal::FilePicker(Box::new(FilePicker::new(
                    &self.import_dir,
                ))));
            }
            (KeyCode::Char('D'), Some((id, name))) => self.confirm_delete_deck(id, &name),
            (KeyCode::Char('s'), _) => self.open_settings(),
            (KeyCode::Char('S'), _) => self.open_stats(),
            (KeyCode::Char('?'), _) => self.modal = Some(Modal::Help),
            _ => {}
        }
    }

    /// Import a chosen deck file and show it in the library.
    pub(super) fn import_path(&mut self, path: &std::path::Path) {
        if let Some(dir) = path.parent() {
            self.import_dir = dir.to_path_buf();
        }
        match crate::files::import_file(&mut self.store, path, None) {
            Ok((id, name, n)) => {
                self.set_status(format!("Imported \"{name}\": {n} questions"));
                let r = self.show_library(0);
                self.report(r);
                if let Screen::Library(lib) = &mut self.screen {
                    if let Some(i) = lib.rows.iter().position(|r| r.deck.id == id) {
                        lib.sel = i;
                    }
                }
            }
            Err(e) => self.set_error(format!("{e:#}")),
        }
    }
}
