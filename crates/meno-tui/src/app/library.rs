//! The deck library: the screen you start on.

use chrono::Utc;
use meno_core::input::{KeyCode, KeyEvent};
use meno_core::store::{DeckId, DeckSummary};
use meno_core::study::DeckProgress;

use meno_core::archive::OnClash;
use meno_core::deckfile::Incoming;

use super::modals::Purpose;
use super::{App, Modal, Screen};
use crate::picker::FilePicker;
use meno_core::input::TextInput;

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
    "↑↓ move · Enter study · o open deck · N new deck from notes · f flashcards · F flashcards, all decks · i import a deck · S stats · s settings · D delete deck · ? help · q quit".into()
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
            (KeyCode::Enter, Some((id, _))) => {
                if lib.rows[lib.sel].deck.item_count == 0 {
                    // Nothing to study yet: show the deck, where notes can be added.
                    let r = self.show_deck(id, 0);
                    self.report(r);
                } else {
                    self.start_endless(id);
                }
            }
            (KeyCode::Char('o' | 'l') | KeyCode::Right, Some((id, _))) => {
                let r = self.show_deck(id, 0);
                self.report(r);
            }
            (KeyCode::Char('f'), Some((id, name))) => self.start_cards(vec![id], name),
            (KeyCode::Char('n'), Some((id, _))) => self.start_endless(id),
            (KeyCode::Char('F'), _) => {
                let ids: Vec<DeckId> = lib.rows.iter().map(|r| r.deck.id).collect();
                self.start_cards(ids, "All decks (interleaved)".into());
            }
            (KeyCode::Char('N'), _) => {
                self.modal = Some(Modal::Prompt {
                    title: "New deck from notes: name".into(),
                    input: TextInput::default(),
                    purpose: Purpose::NewDeck,
                });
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

    /// Import a chosen deck file and show it in the library. A deck of the
    /// same name is the user's call: replace it, or import beside it.
    pub(super) fn import_path(&mut self, path: &std::path::Path) {
        if let Some(dir) = path.parent() {
            self.import_dir = dir.to_path_buf();
        }
        let incoming = match crate::files::read_incoming(path, None) {
            Ok(i) => i,
            Err(e) => return self.set_error(format!("{e:#}")),
        };
        match incoming.clashes(&self.store) {
            Ok(true) => self.modal = Some(Modal::Clash(Box::new(incoming))),
            Ok(false) => self.import_incoming(&incoming, OnClash::New),
            Err(e) => self.set_error(e.to_string()),
        }
    }

    pub(super) fn import_incoming(&mut self, incoming: &Incoming, clash: OnClash) {
        let summary = incoming.summary();
        match incoming.import(&mut self.store, clash) {
            Ok(id) => {
                self.set_status(format!(
                    "Imported \"{}\": {} questions",
                    summary.name, summary.questions
                ));
                let r = self.show_library(0);
                self.report(r);
                if let Screen::Library(lib) = &mut self.screen {
                    if let Some(i) = lib.rows.iter().position(|r| r.deck.id == id) {
                        lib.sel = i;
                    }
                }
            }
            Err(e) => self.set_error(e.to_string()),
        }
    }
}
