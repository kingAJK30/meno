//! Modal dialogs: help, confirmations, text prompts and the file picker.

use meno_core::store::{DeckId, ItemId};
use ratatui::crossterm::event::{KeyCode, KeyEvent};

use super::App;
use crate::files;
use crate::input::TextInput;
use crate::picker::{FilePicker, Outcome as PickOutcome};

/// What a prompt or confirmation is for, so the answer knows what to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Purpose {
    Export(DeckId),
    ExportAnki(DeckId),
    TestTag(DeckId),
    DeleteDeck(DeckId),
    DeleteItem(ItemId),
    DiscardSettings,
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
}

pub fn hint(m: &Modal) -> String {
    match m {
        Modal::FilePicker(_) => "↑↓ move · Enter open or choose · ← parent · type to filter · Tab all files · Ctrl-H hidden · ~ home · Esc cancel".into(),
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
                PickOutcome::Chosen(path) => self.import_path(&path),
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
            Modal::Confirm { text, purpose } => match key.code {
                KeyCode::Char('y' | 'Y') => self.confirmed(purpose),
                KeyCode::Char('n' | 'N') | KeyCode::Esc => {}
                _ => self.modal = Some(Modal::Confirm { text, purpose }),
            },
        }
    }

    fn submit_prompt(&mut self, purpose: Purpose, value: String) {
        match purpose {
            Purpose::TestTag(deck) => self.start_test(deck, (!value.is_empty()).then_some(value)),
            Purpose::Export(deck) if !value.is_empty() => {
                match files::export_file(&self.store, deck, &files::expand(&value)) {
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
            Purpose::DiscardSettings => {
                let r = self.show_library(0);
                self.report(r);
            }
            Purpose::EndRun => self.finish_run(),
            Purpose::Export(_) | Purpose::ExportAnki(_) | Purpose::TestTag(_) => {}
        }
    }
}
