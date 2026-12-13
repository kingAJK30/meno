//! Modal dialogs: help, confirmations, text prompts and the file picker.

use meno_core::input::{KeyCode, KeyEvent};
use meno_core::store::{DeckId, ItemId};

use meno_core::deckfile::Incoming;
use meno_core::notes::NoteId;

use super::notes::NoteReview;
use super::App;
use crate::files;
use crate::picker::{FilePicker, Outcome as PickOutcome, PickMode};
use meno_core::archive::OnClash;
use meno_core::input::{TextArea, TextInput};

/// What a prompt or confirmation is for, so the answer knows what to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Purpose {
    NewDeck,
    Export(DeckId),
    /// Export without review history, for giving the deck to someone else.
    ExportShare(DeckId),
    ExportAnki(DeckId),
    TestTag(DeckId),
    DeleteDeck(DeckId),
    DeleteItem(ItemId),
    DeleteNote(NoteId),
    /// Replace the deck's questions with a fresh set written from its notes.
    Regenerate(DeckId),
    EndRun,
}

pub enum Modal {
    FilePicker(Box<FilePicker>),
    Prompt {
        title: String,
        input: TextInput,
        purpose: Purpose,
    },
    Confirm {
        text: String,
        purpose: Purpose,
    },
    Help,
    /// A deck of that name exists: replace it, or import beside it?
    Clash(Box<Incoming>),
    /// Text a model read from an image, to keep or drop.
    Note(Box<NoteReview>),
    /// Writing or fixing one question in the deck-file format. `id` is None
    /// for a new question.
    EditItem {
        deck: DeckId,
        id: Option<ItemId>,
        area: TextArea,
    },
}

pub fn hint(m: &Modal) -> String {
    match m {
        Modal::FilePicker(_) => "↑↓ move · Enter open or choose · ← parent · type to filter · Tab all files · Ctrl-H hidden · ~ home · Esc cancel".into(),
        Modal::Clash(_) => "r replace the existing deck · n import as a new deck · Esc cancel".into(),
        Modal::Note(_) => "y keep this note · n drop it · Esc drop the rest".into(),
        Modal::Confirm { .. } => "y yes · n or Esc no".into(),
        Modal::EditItem { .. } => "Ctrl-S save · Esc cancel · Enter new line".into(),
        _ => "Enter confirm · Esc cancel".into(),
    }
}

impl App {
    pub(super) fn confirm_delete_deck(&mut self, id: DeckId, name: &str) {
        self.modal = Some(Modal::Confirm {
            text: format!("Delete deck \"{name}\" and all its history? (y/n)"),
            purpose: Purpose::DeleteDeck(id),
        });
    }

    pub(super) fn on_modal_key(&mut self, key: KeyEvent) {
        let Some(modal) = self.modal.take() else {
            return;
        };
        match modal {
            Modal::Help => {} // any key closes it
            Modal::FilePicker(mut picker) => match picker.handle_key(key) {
                PickOutcome::Continue => self.modal = Some(Modal::FilePicker(picker)),
                PickOutcome::Cancel => {}
                PickOutcome::Chosen(path) => match picker.mode {
                    PickMode::Decks => self.import_path(&path),
                    PickMode::Notes(target) => self.notes_chosen(target, &path),
                },
            },
            Modal::Prompt {
                title,
                mut input,
                purpose,
            } => match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => self.submit_prompt(purpose, input.value().trim().to_string()),
                _ => {
                    input.handle(key);
                    self.modal = Some(Modal::Prompt {
                        title,
                        input,
                        purpose,
                    });
                }
            },
            Modal::Clash(incoming) => match key.code {
                KeyCode::Char('r' | 'R') => self.import_incoming(&incoming, OnClash::Replace),
                KeyCode::Char('n' | 'N') => self.import_incoming(&incoming, OnClash::New),
                KeyCode::Esc => {}
                _ => self.modal = Some(Modal::Clash(incoming)),
            },
            Modal::Note(review) => match key.code {
                KeyCode::Char('y' | 'Y') | KeyCode::Enter => self.review_note(review, true),
                KeyCode::Char('n' | 'N') => self.review_note(review, false),
                KeyCode::Esc => {
                    let (deck, first) = (review.deck, review.first_batch);
                    self.finish_review(deck, first);
                }
                _ => self.modal = Some(Modal::Note(review)),
            },
            Modal::EditItem { deck, id, mut area } => {
                let ctrl = key
                    .modifiers
                    .contains(meno_core::input::KeyModifiers::CONTROL);
                match key.code {
                    KeyCode::Esc => {}
                    KeyCode::Char('s') if ctrl => {
                        if !self.save_edited_item(deck, id, area.value()) {
                            self.modal = Some(Modal::EditItem { deck, id, area });
                        }
                    }
                    _ => {
                        area.handle(key);
                        self.modal = Some(Modal::EditItem { deck, id, area });
                    }
                }
            }
            Modal::Confirm { text, purpose } => match key.code {
                KeyCode::Char('y' | 'Y') => self.confirmed(purpose),
                KeyCode::Char('n' | 'N') | KeyCode::Esc => {}
                _ => self.modal = Some(Modal::Confirm { text, purpose }),
            },
        }
    }

    /// Save the text of the question editor. Returns false (with the reason
    /// shown) when it cannot be read, so the editor stays open.
    fn save_edited_item(&mut self, deck: DeckId, id: Option<ItemId>, text: &str) -> bool {
        let draft = match meno_core::format::parse_deck(text) {
            Ok(mut d) if d.items.len() == 1 => d.items.remove(0),
            Ok(_) => {
                self.set_error("Write exactly one question (it starts with Q: or C:)");
                return false;
            }
            Err(e) => {
                self.set_error(format!("Could not read that: {e}"));
                return false;
            }
        };
        let saved = match id {
            Some(id) => self.store.update_item(id, &draft),
            None => self
                .store
                .add_item(deck, &draft, meno_core::store::Source::Human)
                .map(|_| ()),
        };
        if let Err(e) = saved {
            self.set_error(meno_core::friendly::user_message(&e));
            return false;
        }
        self.set_status("Question saved");
        self.refresh_current();
        true
    }

    fn submit_prompt(&mut self, purpose: Purpose, value: String) {
        match purpose {
            Purpose::NewDeck => self.start_new_deck(value),
            Purpose::TestTag(deck) => self.start_test(deck, (!value.is_empty()).then_some(value)),
            Purpose::Export(deck) | Purpose::ExportShare(deck) if !value.is_empty() => {
                let progress = matches!(purpose, Purpose::Export(_));
                match files::export_archive_file(
                    &self.store,
                    deck,
                    &files::expand(&value),
                    progress,
                ) {
                    Ok(n) => self.set_status(format!("Exported {n} questions to {value}")),
                    Err(e) => self.set_error(format!("{e:#}")),
                }
            }
            Purpose::ExportAnki(deck) if !value.is_empty() => {
                match files::export_anki_file(&self.store, deck, &files::expand(&value)) {
                    Ok(n) => self.set_status(format!("Exported {n} notes for Anki to {value}")),
                    Err(e) => self.set_error(format!("{e:#}")),
                }
            }
            _ => {}
        }
    }

    fn confirmed(&mut self, purpose: Purpose) {
        match purpose {
            Purpose::DeleteDeck(id) => {
                let r = self.store.delete_deck(id);
                if self.report(r).is_some() {
                    self.set_status("Deck deleted");
                    let r = self.show_library(0);
                    self.report(r);
                }
            }
            Purpose::DeleteItem(id) => {
                let r = self.store.delete_item(id);
                if self.report(r).is_some() {
                    self.set_status("Question deleted");
                    self.refresh_current();
                }
            }
            Purpose::DeleteNote(id) => {
                let r = self.store.delete_note(id);
                if self.report(r).is_some() {
                    self.set_status("Note deleted; its questions are kept");
                    self.refresh_current();
                }
            }
            Purpose::Regenerate(deck) => self.regenerate(deck),
            Purpose::EndRun => self.finish_run(),
            Purpose::NewDeck
            | Purpose::Export(_)
            | Purpose::ExportShare(_)
            | Purpose::ExportAnki(_)
            | Purpose::TestTag(_) => {}
        }
    }
}
