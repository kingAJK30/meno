//! One deck: its questions and its notes side by side, and the way into every
//! study mode.

use meno_core::input::{KeyCode, KeyEvent};
use meno_core::notes::NoteInfo;
use meno_core::schedule::MemoryState;
use meno_core::session::jobs::plan_regeneration;
use meno_core::store::{DeckId, DeckSummary, Item};

use super::modals::Purpose;
use super::{App, Modal, Screen};
use crate::picker::NotesTarget;
use meno_core::input::{TextArea, TextInput};

pub struct ItemRow {
    pub item: Item,
    pub state: Option<MemoryState>,
}

/// Which half of the deck screen the cursor is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Questions,
    Notes,
}

pub struct DeckView {
    pub deck: DeckSummary,
    pub notes: Vec<NoteInfo>,
    pub rows: Vec<ItemRow>,
    pub sel: usize,
    pub note_sel: usize,
    pub focus: Pane,
}

pub fn hint(dv: &DeckView) -> String {
    match dv.focus {
        Pane::Questions => "↑↓ move · Enter edit · + add question · x flag · d delete question · n study · f flashcards · t test · T test one tag · g write more questions · R rebuild from notes · a add notes · Tab notes · e export · X export to share · E export for Anki · D delete deck · ? help · Esc back".into(),
        Pane::Notes => "↑↓ move · d delete note · a add notes · Tab questions · n study · f flashcards · t test · T test one tag · g write more questions · R rebuild from notes · e export · X export to share · E export for Anki · D delete deck · ? help · Esc back".into(),
    }
}

fn file_stem(name: &str) -> String {
    name.replace(['/', ' '], "_")
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

impl App {
    pub(super) fn show_deck(&mut self, id: DeckId, sel: usize) -> anyhow::Result<()> {
        let Some(deck) = self.store.deck(id)? else {
            return self.show_library(0);
        };
        let mut rows = Vec::new();
        for item in self.store.items(id)? {
            let state = self.store.memory_state(item.id)?;
            rows.push(ItemRow { item, state });
        }
        let notes = self.store.notes(id)?;
        let sel = sel.min(rows.len().saturating_sub(1));
        // Refreshing the deck that is already open keeps the cursor where it was.
        let (focus, note_sel) = match &self.screen {
            Screen::Deck(old) if old.deck.id == id => (old.focus, old.note_sel),
            _ => (Pane::Questions, 0),
        };
        let note_sel = note_sel.min(notes.len().saturating_sub(1));
        self.screen = Screen::Deck(DeckView {
            deck,
            notes,
            rows,
            sel,
            note_sel,
            focus,
        });
        Ok(())
    }

    pub(super) fn deck_key(&mut self, key: KeyEvent) {
        let Screen::Deck(dv) = &mut self.screen else {
            return;
        };
        let (deck_id, sel, name) = (dv.deck.id, dv.sel, dv.deck.name.clone());
        // Moving about and deleting act on the half with the cursor.
        let in_notes = dv.focus == Pane::Notes;
        let n = if in_notes {
            dv.notes.len()
        } else {
            dv.rows.len()
        };
        let selected_item = if in_notes {
            None
        } else {
            dv.rows.get(sel).map(|r| (r.item.id, r.item.flagged))
        };
        match (key.code, selected_item) {
            // The two halves are side by side: Right and Left cross between
            // them, as does Tab. Left from the questions leaves the deck, as before.
            (KeyCode::Tab, _) => {
                dv.focus = if in_notes {
                    Pane::Questions
                } else {
                    Pane::Notes
                };
            }
            (KeyCode::Right | KeyCode::Char('l' | 'o'), _) if !in_notes => dv.focus = Pane::Notes,
            (KeyCode::Left | KeyCode::Char('h'), _) if in_notes => dv.focus = Pane::Questions,
            (KeyCode::Esc | KeyCode::Char('h' | 'q') | KeyCode::Left, _) => {
                let r = self.show_library(0);
                self.report(r);
            }
            (KeyCode::Down | KeyCode::Char('j'), _) if n > 0 => {
                if in_notes {
                    dv.note_sel = (dv.note_sel + 1) % n;
                } else {
                    dv.sel = (sel + 1) % n;
                }
            }
            (KeyCode::Up | KeyCode::Char('k'), _) if n > 0 => {
                if in_notes {
                    dv.note_sel = (dv.note_sel + n - 1) % n;
                } else {
                    dv.sel = (sel + n - 1) % n;
                }
            }
            (KeyCode::Char('d'), _) if in_notes => {
                if let Some(note) = dv.notes.get(dv.note_sel) {
                    self.modal = Some(Modal::Confirm {
                        text: format!(
                            "Delete the note \"{}\"? Its questions are kept. (y/n)",
                            note.filename
                        ),
                        purpose: Purpose::DeleteNote(note.id),
                    });
                }
            }
            (KeyCode::Enter, Some((id, _))) => {
                if let Some(row) = dv.rows.get(sel) {
                    let area = TextArea::new(&meno_core::format::write_item(&row.item.draft));
                    self.modal = Some(Modal::EditItem {
                        deck: deck_id,
                        id: Some(id),
                        area,
                    });
                }
            }
            (KeyCode::Char('+'), _) => {
                self.modal = Some(Modal::EditItem {
                    deck: deck_id,
                    id: None,
                    area: TextArea::new("Q: \nA: "),
                });
            }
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
                if self.spawn_generation(deck_id, vec![], count) {
                    self.set_status(format!(
                        "Generating {count} new questions in the background…"
                    ));
                }
            }
            (KeyCode::Char('R'), _) => self.ask_regenerate(deck_id),
            (KeyCode::Char('e'), _) => {
                self.modal = Some(Modal::Prompt {
                    title: "Export deck, with your progress, to file (.meno)".into(),
                    input: TextInput::new(&format!("{}.meno", file_stem(&name))),
                    purpose: Purpose::Export(deck_id),
                });
            }
            (KeyCode::Char('X'), _) => {
                self.modal = Some(Modal::Prompt {
                    title: "Export to share, without your progress (.meno)".into(),
                    input: TextInput::new(&format!("{}.meno", file_stem(&name))),
                    purpose: Purpose::ExportShare(deck_id),
                });
            }
            (KeyCode::Char('a'), _) => self.pick_notes(NotesTarget::Deck(deck_id)),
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

    /// `R`: say what regenerating would do, and ask before doing it.
    fn ask_regenerate(&mut self, deck: DeckId) {
        if self.jobs.pending() > 0 {
            return self.set_error(
                "Notes or questions are still being written. Wait for that to finish, then regenerate",
            );
        }
        let plan = match plan_regeneration(&self.store, deck, &self.cfg) {
            Ok(p) => p,
            Err(e) => return self.set_error(e),
        };
        if plan.notes == 0 {
            return self.set_error(
                "This deck has no notes. Add some with a: new questions are written from them",
            );
        }
        if plan.replacing == 0 {
            // Nothing to lose, so no need to ask.
            return self.regenerate(deck);
        }
        let kept = match plan.kept {
            0 => String::new(),
            1 => " The flagged question stays.".to_string(),
            k => format!(" The {k} flagged questions stay."),
        };
        self.modal = Some(Modal::Confirm {
            text: format!(
                "Replace {} question{} with {} new ones written from your {} note{}? Their study history is lost.{kept} (y/n)",
                plan.replacing,
                plural(plan.replacing),
                plan.count,
                plan.notes,
                plural(plan.notes),
            ),
            purpose: Purpose::Regenerate(deck),
        });
    }

    /// Start the regeneration. The old questions stay until the new ones arrive.
    pub(super) fn regenerate(&mut self, deck: DeckId) {
        let started = meno_core::session::jobs::request_regeneration(
            &self.store,
            &mut self.jobs,
            &self.derived.llm,
            &self.cfg,
            deck,
        );
        match started {
            Ok(plan) => self.set_status(format!(
                "Regenerating: writing {} questions from your notes. The old ones stay until the new ones arrive…",
                plan.count
            )),
            Err(e) => self.set_error(e),
        }
    }
}
