//! The deck library: the screen you start on.

use chrono::Utc;
use meno_core::input::{KeyCode, KeyEvent};
use meno_core::store::DeckSummary;
use meno_core::study::DeckProgress;

use meno_core::archive::OnClash;
use meno_core::deckfile::Incoming;

#[cfg(test)]
use super::keys::binds_char;
use super::keys::{bind, footer, lookup, Binding};
use super::modals::Menu;
use super::{App, Modal, Screen};

pub struct DeckRow {
    pub deck: DeckSummary,
    pub progress: DeckProgress,
}

#[derive(Default)]
pub struct Library {
    pub rows: Vec<DeckRow>,
    pub sel: usize,
}

/// What a key does on the library.
#[derive(Clone, Copy)]
enum Act {
    Down,
    Up,
    Study,
    Open,
    NewDeck,
    AllCards,
    Stats,
    Settings,
    Delete,
    Help,
    Quit,
}

/// Every key the library answers to. The footer shows only the few a person
/// reaches for first (those with `shown` text); the rest are in the help (`?`).
const KEYS: &[Binding<Act>] = &[
    bind!([KeyCode::Down, KeyCode::Char('j')], "", "", Act::Down),
    bind!([KeyCode::Up, KeyCode::Char('k')], "", "", Act::Up),
    bind!(
        [KeyCode::Enter, KeyCode::Char('n')],
        "Enter",
        "study",
        Act::Study
    ),
    bind!(
        [KeyCode::Char('o'), KeyCode::Char('l'), KeyCode::Right],
        "o",
        "open",
        Act::Open
    ),
    bind!(
        [KeyCode::Char('N'), KeyCode::Char('i')],
        "N",
        "new deck",
        Act::NewDeck
    ),
    bind!(
        [KeyCode::Char('F')],
        "",
        "flashcards, all decks",
        Act::AllCards
    ),
    bind!([KeyCode::Char('S')], "", "stats", Act::Stats),
    bind!([KeyCode::Char('s')], "", "settings", Act::Settings),
    bind!([KeyCode::Char('D')], "", "delete deck", Act::Delete),
    bind!([KeyCode::Char('?')], "?", "more", Act::Help),
    bind!([KeyCode::Char('q'), KeyCode::Esc], "q", "quit", Act::Quit),
];

pub fn hint() -> String {
    footer(&[KEYS])
}

/// Whether the library has a binding on this printable key (for tests).
#[cfg(test)]
pub fn binds(c: char) -> bool {
    binds_char(KEYS, c)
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
        let Some(act) = lookup(KEYS, key.code) else {
            return;
        };
        let n = lib.rows.len();
        let selected = lib
            .rows
            .get(lib.sel)
            .map(|r| (r.deck.id, r.deck.name.clone(), r.deck.item_count));
        match (act, selected) {
            (Act::Quit, _) => self.quit = true,
            (Act::Down, _) if n > 0 => lib.sel = (lib.sel + 1) % n,
            (Act::Up, _) if n > 0 => lib.sel = (lib.sel + n - 1) % n,
            (Act::Study, Some((id, _, 0))) | (Act::Open, Some((id, _, _))) => {
                // Nothing to study yet shows the deck, where notes can be added.
                let r = self.show_deck(id, 0);
                self.report(r);
            }
            (Act::Study, Some((id, _, _))) => self.start_endless(id),
            (Act::AllCards, _) => self.start_cards(None),
            (Act::NewDeck, _) => self.modal = Some(Modal::Menu(Menu::new_deck())),
            (Act::Delete, Some((id, name, _))) => self.confirm_delete_deck(id, &name),
            (Act::Settings, _) => self.open_settings(),
            (Act::Stats, _) => self.open_stats(),
            (Act::Help, _) => self.modal = Some(Modal::Help),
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
