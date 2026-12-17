//! Modal dialogs: help, confirmations, text prompts and the file picker.

use meno_core::input::{KeyCode, KeyEvent};
use meno_core::store::{DeckId, ItemId};

use meno_core::deckfile::Incoming;
use meno_core::notes::NoteId;

use super::{App, Screen};
use crate::files;
use crate::picker::{FilePicker, Outcome as PickOutcome, PickMode};
use meno_core::archive::OnClash;
use meno_core::config::{Difficulty, QuestionType};
use meno_core::input::{TextArea, TextInput};

/// What a prompt or confirmation is for, so the answer knows what to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Purpose {
    NewDeck,
    Export(DeckId),
    /// Export without review history, for giving the deck to someone else.
    ExportShare(DeckId),
    ExportAnki(DeckId),
    DeleteDeck(DeckId),
    DeleteItem(ItemId),
    DeleteNote(NoteId),
    /// Replace the deck's questions with a fresh set written from its notes.
    Regenerate(DeckId),
    EndRun,
    /// A question about the explanation of a wrong answer.
    FollowUp,
    Critique,
    AddCategory(DeckId),
    RenameCategory(DeckId, String),
    DeleteCategory(DeckId, String),
    /// Merge categories as the model proposed.
    ApplyMerge,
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
    Note(Box<meno_core::session::intake::Intake>),
    /// Writing or fixing one question in the deck-file format. `id` is None
    /// for a new question.
    EditItem {
        deck: DeckId,
        id: Option<ItemId>,
        area: TextArea,
    },
    /// Choosing how a deck's new questions are written.
    Style(StyleForm),
    /// A few lettered choices for one action, such as the kinds of export.
    Menu(Menu),
}

/// What picking an entry of a [`Menu`] does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Then {
    /// Export the deck with your progress: a backup.
    Backup(DeckId),
    /// Export without progress, to give to someone.
    Share(DeckId),
    /// Export a tab-separated file for Anki.
    Anki(DeckId),
    /// Ask the model for more questions beside the ones the deck has.
    WriteMore(DeckId),
    /// Replace the deck's questions with a fresh set from its notes.
    Rebuild(DeckId),
    NewFromNotes,
    ImportFile,
}

/// A short list of choices, each picked by one letter.
pub struct Menu {
    pub title: String,
    pub items: Vec<(char, String, Then)>,
}

impl Menu {
    fn new(title: &str, items: &[(char, &str, Then)]) -> Self {
        Menu {
            title: title.into(),
            items: items
                .iter()
                .map(|(k, label, then)| (*k, label.to_string(), then.clone()))
                .collect(),
        }
    }

    pub fn export(deck: DeckId) -> Self {
        Menu::new(
            "Export this deck",
            &[
                (
                    'b',
                    "Backup, with your progress (.meno)",
                    Then::Backup(deck),
                ),
                (
                    's',
                    "To share, without your progress (.meno)",
                    Then::Share(deck),
                ),
                ('a', "For Anki (text file)", Then::Anki(deck)),
            ],
        )
    }

    pub fn write(deck: DeckId) -> Self {
        Menu::new(
            "Write questions",
            &[
                (
                    'a',
                    "Add more, beside the ones you have",
                    Then::WriteMore(deck),
                ),
                (
                    'r',
                    "Replace them all, from your notes",
                    Then::Rebuild(deck),
                ),
            ],
        )
    }

    pub fn new_deck() -> Self {
        Menu::new(
            "New deck",
            &[
                ('n', "From your notes", Then::NewFromNotes),
                ('f', "From a deck file", Then::ImportFile),
            ],
        )
    }
}

/// The deck style being chosen: three difficulty levels, then three kinds of
/// question, each ticked or not, with a cursor over the six rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleForm {
    pub deck: DeckId,
    pub difficulty: [bool; 3],
    pub types: [bool; 3],
    pub cursor: usize,
    /// Standing rules from critiquing questions; each can be removed here.
    pub avoid: Vec<String>,
}

impl StyleForm {
    pub fn new(deck: DeckId, style: &meno_core::config::Style) -> Self {
        let allowed = style.allowed_types();
        StyleForm {
            deck,
            difficulty: Difficulty::ALL.map(|d| style.difficulty.contains(&d)),
            types: QuestionType::ALL.map(|t| allowed.contains(&t)),
            cursor: 0,
            avoid: style.avoid.clone(),
        }
    }

    pub fn style(&self) -> meno_core::config::Style {
        meno_core::config::Style {
            difficulty: Difficulty::ALL
                .into_iter()
                .zip(self.difficulty)
                .filter_map(|(d, on)| on.then_some(d))
                .collect(),
            types: QuestionType::ALL
                .into_iter()
                .zip(self.types)
                .filter_map(|(t, on)| on.then_some(t))
                .collect(),
            avoid: self.avoid.clone(),
        }
    }

    /// How many rows the form has: three levels, three kinds, then the rules.
    pub fn rows(&self) -> usize {
        6 + self.avoid.len()
    }

    /// Remove the rule under the cursor, if the cursor is on one.
    fn remove_rule(&mut self) {
        if self.cursor >= 6 {
            self.avoid.remove(self.cursor - 6);
            self.cursor = self.cursor.min(self.rows() - 1);
        }
    }

    fn toggle(&mut self) {
        match self.cursor {
            i @ 0..=2 => self.difficulty[i] = !self.difficulty[i],
            i @ 3..=5 => self.types[i - 3] = !self.types[i - 3],
            _ => {}
        }
    }
}

pub fn hint(m: &Modal) -> String {
    match m {
        Modal::FilePicker(p) if matches!(p.mode, PickMode::Folder(_)) => {
            "↑↓ move · Enter open a folder · Ctrl-D save here · ← up · Esc cancel".into()
        }
        Modal::FilePicker(p) if matches!(p.mode, PickMode::Notes(_)) => {
            "↑↓ move · Space tick several · Enter choose · ← up · Esc cancel".into()
        }
        Modal::FilePicker(_) => {
            "↑↓ move · Enter choose · ← up · type to filter · Esc cancel".into()
        }
        Modal::Clash(_) => {
            "r replace the existing deck · n import as a new deck · Esc cancel".into()
        }
        Modal::Note(_) => "y keep this note · n drop it · Esc drop the rest".into(),
        Modal::Confirm { .. } => "y yes · n or Esc no".into(),
        Modal::EditItem { .. } => "Ctrl-S save · Esc cancel · Enter new line".into(),
        Modal::Style(_) => {
            "↑↓ move · Space tick · x remove a rule · Enter save · Esc cancel".into()
        }
        Modal::Menu(m) => {
            let keys: Vec<String> = m
                .items
                .iter()
                .map(|(k, label, _)| {
                    let first = label.split([',', '(']).next().unwrap_or(label).trim();
                    format!("{k} {}", first.to_lowercase())
                })
                .collect();
            format!("{} · Esc cancel", keys.join(" · "))
        }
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
                    PickMode::Folder(kind) => self.export_folder_chosen(kind, &path),
                    PickMode::Notes(target) => self.notes_chosen(target, &[path]),
                },
                PickOutcome::ChosenMany(paths) => {
                    if let PickMode::Notes(target) = picker.mode {
                        self.notes_chosen(target, &paths);
                    }
                }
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
                KeyCode::Char('y' | 'Y') | KeyCode::Enter => self.review_note(*review, true),
                KeyCode::Char('n' | 'N') => self.review_note(*review, false),
                KeyCode::Esc => self.finish_intake(*review),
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
            Modal::Menu(menu) => match key.code {
                KeyCode::Esc => {}
                KeyCode::Char(c) => {
                    let c = c.to_ascii_lowercase();
                    match menu.items.iter().find(|(k, _, _)| *k == c) {
                        Some((_, _, then)) => {
                            let then = then.clone();
                            self.run_then(then);
                        }
                        None => self.modal = Some(Modal::Menu(menu)),
                    }
                }
                _ => self.modal = Some(Modal::Menu(menu)),
            },
            Modal::Style(mut form) => match key.code {
                KeyCode::Esc => {}
                KeyCode::Up | KeyCode::Char('k') => {
                    form.cursor = form.cursor.saturating_sub(1);
                    self.modal = Some(Modal::Style(form));
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    form.cursor = (form.cursor + 1).min(form.rows() - 1);
                    self.modal = Some(Modal::Style(form));
                }
                KeyCode::Char(' ') => {
                    form.toggle();
                    self.modal = Some(Modal::Style(form));
                }
                KeyCode::Delete | KeyCode::Char('x') => {
                    form.remove_rule();
                    self.modal = Some(Modal::Style(form));
                }
                KeyCode::Enter => self.save_style(&form),
                _ => self.modal = Some(Modal::Style(form)),
            },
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
            self.set_error(meno_core::friendly::save_problem(&e));
            return false;
        }
        self.set_status("Question saved");
        if let (Some(id), Screen::Run(run)) = (id, &mut self.screen) {
            run.item_edited(id, draft);
        }
        self.refresh_current();
        true
    }

    /// Open the picker for how this deck's new questions are written.
    pub(super) fn open_style(&mut self, deck: DeckId) {
        match self.store.deck_style(deck) {
            Ok(style) => self.modal = Some(Modal::Style(StyleForm::new(deck, &style))),
            Err(e) => self.set_error(e.to_string()),
        }
    }

    fn save_style(&mut self, form: &StyleForm) {
        let style = form.style();
        if let Err(e) = self.store.set_deck_style(form.deck, &style) {
            self.set_error(e.to_string());
            return;
        }
        self.set_status(format!("New questions: {}", style.summary()));
        self.refresh_current();
    }

    fn submit_prompt(&mut self, purpose: Purpose, value: String) {
        match purpose {
            Purpose::NewDeck => self.start_new_deck(value),
            Purpose::FollowUp => {
                self.with_run(|run, env| run.ask_followup(&value, env));
            }
            Purpose::AddCategory(_) | Purpose::RenameCategory(..) | Purpose::DeleteCategory(..) => {
                self.category_prompt(purpose, value)
            }
            Purpose::Critique => {
                if let Some(signal) = self.with_run(|run, env| run.critique(&value, env)) {
                    self.settle(signal);
                }
            }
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
            Purpose::ApplyMerge => self.apply_merge(),
            Purpose::NewDeck
            | Purpose::FollowUp
            | Purpose::Critique
            | Purpose::AddCategory(_)
            | Purpose::RenameCategory(..)
            | Purpose::DeleteCategory(..)
            | Purpose::Export(_)
            | Purpose::ExportShare(_)
            | Purpose::ExportAnki(_) => {}
        }
    }
}
