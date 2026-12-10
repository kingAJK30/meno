//! One deck: its questions, and the way into every study mode.

use meno_core::schedule::MemoryState;
use meno_core::store::{DeckId, DeckSummary, Item};
use ratatui::crossterm::event::{KeyCode, KeyEvent};

use super::modals::Purpose;
use super::{App, Modal, Screen};
use crate::input::TextInput;

pub struct ItemRow {
    pub item: Item,
    pub state: Option<MemoryState>,
}

pub struct DeckView {
    pub deck: DeckSummary,
    pub rows: Vec<ItemRow>,
    pub sel: usize,
}

pub fn hint() -> String {
    "n endless · t test · T by tag · f cards · g generate · e export · E Anki · x flag · d delete · Esc back".into()
}

fn file_stem(name: &str) -> String {
    name.replace(['/', ' '], "_")
}

impl App {
    pub(super) fn show_deck(&mut self, id: DeckId, sel: usize) -> anyhow::Result<()> {
        let Some(deck) = self.store.decks()?.into_iter().find(|d| d.id == id) else {
            return self.show_library(0);
        };
        let mut rows = Vec::new();
        for item in self.store.items(id)? {
            let state = self.store.memory_state(item.id)?;
            rows.push(ItemRow { item, state });
        }
        let sel = sel.min(rows.len().saturating_sub(1));
        self.screen = Screen::Deck(DeckView { deck, rows, sel });
        Ok(())
    }

    pub(super) fn deck_key(&mut self, key: KeyEvent) {
        let Screen::Deck(dv) = &mut self.screen else {
            return;
        };
        let n = dv.rows.len();
        let (deck_id, sel, name) = (dv.deck.id, dv.sel, dv.deck.name.clone());
        let selected_item = dv.rows.get(sel).map(|r| (r.item.id, r.item.flagged));
        match (key.code, selected_item) {
            (KeyCode::Esc | KeyCode::Char('h' | 'q') | KeyCode::Left, _) => {
                let r = self.show_library(0);
                self.report(r);
            }
            (KeyCode::Down | KeyCode::Char('j'), _) if n > 0 => dv.sel = (sel + 1) % n,
            (KeyCode::Up | KeyCode::Char('k'), _) if n > 0 => dv.sel = (sel + n - 1) % n,
            (KeyCode::Char('t'), _) => self.start_test(deck_id, None),
            (KeyCode::Char('n'), _) => self.start_endless(deck_id),
            (KeyCode::Char('f'), _) => self.start_cards(vec![deck_id], name),
            (KeyCode::Char('T'), _) => {
                self.modal = Some(Modal::Prompt {
                    title: "Test only items tagged (blank = all)".into(),
                    input: TextInput::default(),
                    purpose: Purpose::TestTag(deck_id),
                });
            }
            (KeyCode::Char('g'), _) => {
                let count = match self.cfg.generation.count {
                    0 => 5,
                    n => n,
                };
                if self.spawn_generation(deck_id, vec![], count, None) {
                    self.set_status(format!(
                        "Generating {count} new questions in the background…"
                    ));
                }
            }
            (KeyCode::Char('e'), _) => {
                self.modal = Some(Modal::Prompt {
                    title: "Export deck to file".into(),
                    input: TextInput::new(&format!("{}.txt", file_stem(&name))),
                    purpose: Purpose::Export(deck_id),
                });
            }
            (KeyCode::Char('E'), _) => {
                self.modal = Some(Modal::Prompt {
                    title: "Export for Anki import (tab-separated)".into(),
                    input: TextInput::new(&format!("{}-anki.txt", file_stem(&name))),
                    purpose: Purpose::ExportAnki(deck_id),
                });
            }
            (KeyCode::Char('x'), Some((id, flagged))) => {
                let r = self.store.set_flagged(id, !flagged);
                if self.report(r).is_some() {
                    self.set_status(if flagged {
                        "Unflagged"
                    } else {
                        "Flagged: excluded from tests and study"
                    });
                    let r = self.show_deck(deck_id, sel);
                    self.report(r);
                }
            }
            (KeyCode::Char('d'), Some((id, _))) => {
                self.modal = Some(Modal::Confirm {
                    text: "Delete this question and its history? (y/n)".into(),
                    purpose: Purpose::DeleteItem(id),
                });
            }
            (KeyCode::Char('D'), _) => self.confirm_delete_deck(deck_id, &name),
            (KeyCode::Char('?'), _) => self.modal = Some(Modal::Help),
            _ => {}
        }
    }
}
