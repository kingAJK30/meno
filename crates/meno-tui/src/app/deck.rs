//! One deck: its questions and its notes side by side, and the way into every
//! study mode.

use meno_core::input::{KeyCode, KeyEvent};
use meno_core::notes::NoteInfo;
use meno_core::schedule::MemoryState;
use meno_core::session::jobs::plan_regeneration;
use meno_core::store::{DeckId, DeckSummary, Item};

#[cfg(test)]
use super::keys::binds_char;
use super::keys::{bind, footer, lookup, Binding};
use super::modals::{Menu, Purpose, Then};
use super::{App, Modal, Screen};
use crate::picker::{ExportKind, FilePicker, NotesTarget};
use meno_core::input::{TextArea, TextInput};

/// One category of the deck, for the left half of the deck screen.
pub struct CategoryRow {
    pub name: String,
    pub mastery: f64,
    pub questions: usize,
}

pub struct ItemRow {
    pub item: Item,
    pub state: Option<MemoryState>,
}

/// Which half of the deck screen the cursor is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    /// The deck's categories with their mastery (the default left half).
    Categories,
    /// The list of every question, opened with `l`.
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
    /// Which list fills the left half: the categories, or every question.
    pub left: Pane,
    pub categories: Vec<CategoryRow>,
    pub cat_sel: usize,
    /// How this deck's new questions are written.
    pub style: meno_core::config::Style,
    /// How well each concept is known, weakest first.
    pub mastery: Vec<meno_core::mastery::ConceptMastery>,
    /// Whether new questions are written while studying this deck.
    pub generates: bool,
}

/// What a key does on the deck screen.
#[derive(Clone, Copy)]
enum Act {
    Down,
    Up,
    SwitchPane,
    ToNotes,
    ToQuestions,
    Back,
    Edit,
    Add,
    DeleteItem,
    DeleteNote,
    Study,
    Cards,
    More,
    Export,
    AddNotes,
    DeleteDeck,
    Help,
    Style,
    Generating,
    RenameCategory,
    DeleteCategory,
    AddCategory,
    Tidy,
    Propose,
    Refile,
    ShowQuestions,
}

/// Keys of the categories half.
const CATEGORIES: &[Binding<Act>] = &[
    bind!([KeyCode::Down, KeyCode::Char('j')], "", "", Act::Down),
    bind!([KeyCode::Up, KeyCode::Char('k')], "", "", Act::Up),
    bind!(
        [KeyCode::Enter, KeyCode::Char('r')],
        "",
        "rename (or merge) the category",
        Act::RenameCategory
    ),
    bind!([KeyCode::Char('c')], "", "new category", Act::AddCategory),
    bind!(
        [KeyCode::Char('d')],
        "",
        "delete category",
        Act::DeleteCategory
    ),
    bind!(
        [KeyCode::Char('T')],
        "",
        "merge into broad categories",
        Act::Tidy
    ),
    bind!(
        [KeyCode::Char('R')],
        "",
        "file the questions under the categories again",
        Act::Refile
    ),
    bind!(
        [KeyCode::Char('P')],
        "",
        "find categories for all the notes",
        Act::Propose
    ),
    bind!([KeyCode::Char('l')], "l", "questions", Act::ShowQuestions),
    bind!([KeyCode::Tab], "", "notes", Act::SwitchPane),
    bind!([KeyCode::Right, KeyCode::Char('o')], "", "", Act::ToNotes),
];

/// Keys of the questions half. Footers show only the few keys a person reaches
/// for first (those with `shown` text); the rest are in the help (`?`).
const QUESTIONS: &[Binding<Act>] = &[
    bind!([KeyCode::Down, KeyCode::Char('j')], "", "", Act::Down),
    bind!([KeyCode::Up, KeyCode::Char('k')], "", "", Act::Up),
    bind!([KeyCode::Enter], "Enter", "edit", Act::Edit),
    bind!([KeyCode::Char('d')], "", "delete question", Act::DeleteItem),
    bind!([KeyCode::Tab], "", "notes", Act::SwitchPane),
    bind!(
        [KeyCode::Right, KeyCode::Char('l'), KeyCode::Char('o')],
        "",
        "",
        Act::ToNotes
    ),
];

/// Keys of the notes half.
const NOTES: &[Binding<Act>] = &[
    bind!([KeyCode::Down, KeyCode::Char('j')], "", "", Act::Down),
    bind!([KeyCode::Up, KeyCode::Char('k')], "", "", Act::Up),
    bind!([KeyCode::Char('d')], "d", "delete note", Act::DeleteNote),
    bind!([KeyCode::Tab], "Tab", "questions", Act::SwitchPane),
    bind!(
        [KeyCode::Left, KeyCode::Char('h')],
        "",
        "",
        Act::ToQuestions
    ),
];

/// Keys that work on both halves.
const COMMON: &[Binding<Act>] = &[
    bind!([KeyCode::Char('n')], "n", "study", Act::Study),
    bind!([KeyCode::Char('m')], "m", "style", Act::Style),
    bind!(
        [KeyCode::Char('t')],
        "",
        "new questions on/off",
        Act::Generating
    ),
    bind!([KeyCode::Char('a')], "a", "add notes", Act::AddNotes),
    bind!([KeyCode::Char('f')], "", "flashcards", Act::Cards),
    bind!([KeyCode::Char('g')], "", "write questions", Act::More),
    bind!([KeyCode::Char('e')], "", "export", Act::Export),
    bind!([KeyCode::Char('D')], "", "delete deck", Act::DeleteDeck),
    bind!([KeyCode::Char('+')], "", "add question", Act::Add),
];

/// The keys that end the footer: help, and the way out.
const LEAVE: &[Binding<Act>] = &[
    bind!([KeyCode::Char('?')], "?", "more", Act::Help),
    bind!(
        [
            KeyCode::Esc,
            KeyCode::Char('h'),
            KeyCode::Char('q'),
            KeyCode::Left
        ],
        "Esc",
        "back",
        Act::Back
    ),
];

fn table(pane: Pane) -> &'static [Binding<Act>] {
    match pane {
        Pane::Categories => CATEGORIES,
        Pane::Questions => QUESTIONS,
        Pane::Notes => NOTES,
    }
}

pub fn hint(dv: &DeckView) -> String {
    footer(&[COMMON, table(dv.focus), LEAVE])
}

/// Whether the questions half has a binding on this printable key (for tests).
#[cfg(test)]
pub fn binds(c: char) -> bool {
    binds_char(QUESTIONS, c)
        || binds_char(CATEGORIES, c)
        || binds_char(COMMON, c)
        || binds_char(LEAVE, c)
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
        let fresh = !matches!(&self.screen, Screen::Deck(old) if old.deck.id == id);
        let (focus, left, note_sel, cat_sel) = match &self.screen {
            Screen::Deck(old) if old.deck.id == id => {
                (old.focus, old.left, old.note_sel, old.cat_sel)
            }
            _ => (Pane::Categories, Pane::Categories, 0, 0),
        };
        let mastery = self.store.mastery(id, chrono::Utc::now())?;
        let counts = self.store.category_counts(id)?;
        let mut categories: Vec<CategoryRow> = counts
            .into_iter()
            .map(|(name, questions)| CategoryRow {
                mastery: mastery
                    .iter()
                    .find(|m| m.name == name)
                    .map_or(0.0, |m| m.mastery),
                name,
                questions,
            })
            .collect();
        categories.sort_by(|a, b| {
            a.mastery
                .partial_cmp(&b.mastery)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.name.cmp(&b.name))
        });
        let cat_sel = cat_sel.min(categories.len().saturating_sub(1));
        let note_sel = note_sel.min(notes.len().saturating_sub(1));
        self.screen = Screen::Deck(DeckView {
            deck,
            notes,
            rows,
            sel,
            note_sel,
            focus,
            left,
            categories,
            cat_sel,
            style: self.store.deck_style(id)?,
            mastery,
            generates: self
                .store
                .deck_generates(id)?
                .unwrap_or(self.cfg.study.generate_in_endless),
        });
        if fresh {
            if let Screen::Deck(dv) = &self.screen {
                let n = dv.categories.len();
                if n > meno_core::categories::TOO_MANY {
                    self.set_status(format!(
                        "This deck has {n} narrow topics. Press T to merge them into a few broad categories"
                    ));
                }
            }
        }
        Ok(())
    }

    pub(super) fn deck_key(&mut self, key: KeyEvent) {
        let Screen::Deck(dv) = &mut self.screen else {
            return;
        };
        let Some(act) = lookup(table(dv.focus), key.code)
            .or_else(|| lookup(COMMON, key.code))
            .or_else(|| lookup(LEAVE, key.code))
        else {
            return;
        };
        let (deck_id, sel, name) = (dv.deck.id, dv.sel, dv.deck.name.clone());
        // Moving about acts on the half with the cursor.
        let in_notes = dv.focus == Pane::Notes;
        let in_categories = dv.focus == Pane::Categories;
        let n = if in_notes {
            dv.notes.len()
        } else if in_categories {
            dv.categories.len()
        } else {
            dv.rows.len()
        };
        let category = dv
            .categories
            .get(dv.cat_sel)
            .map(|c| (c.name.clone(), c.questions));
        let selected = dv.rows.get(sel).map(|r| r.item.id);
        match act {
            Act::SwitchPane => {
                dv.focus = if in_notes { dv.left } else { Pane::Notes };
            }
            Act::ToNotes => dv.focus = Pane::Notes,
            Act::ToQuestions => dv.focus = dv.left,
            Act::ShowQuestions => {
                dv.left = Pane::Questions;
                dv.focus = Pane::Questions;
            }
            Act::Back if dv.focus == Pane::Questions => {
                dv.left = Pane::Categories;
                dv.focus = Pane::Categories;
            }
            Act::Back => {
                let r = self.show_library(0);
                self.report(r);
            }
            Act::Down if n > 0 => {
                if in_notes {
                    dv.note_sel = (dv.note_sel + 1) % n;
                } else if in_categories {
                    dv.cat_sel = (dv.cat_sel + 1) % n;
                } else {
                    dv.sel = (sel + 1) % n;
                }
            }
            Act::Up if n > 0 => {
                if in_notes {
                    dv.note_sel = (dv.note_sel + n - 1) % n;
                } else if in_categories {
                    dv.cat_sel = (dv.cat_sel + n - 1) % n;
                } else {
                    dv.sel = (sel + n - 1) % n;
                }
            }
            Act::DeleteNote => {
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
            Act::Edit => {
                if let Some(row) = dv.rows.get(sel) {
                    let area = TextArea::new(&meno_core::format::write_item(&row.item.draft));
                    self.modal = Some(Modal::EditItem {
                        deck: deck_id,
                        id: Some(row.item.id),
                        area,
                    });
                }
            }
            Act::Add => {
                self.modal = Some(Modal::EditItem {
                    deck: deck_id,
                    id: None,
                    area: TextArea::new("Q: \nA: "),
                });
            }
            Act::Study => self.start_endless(deck_id),
            Act::Style => self.open_style(deck_id),
            Act::Generating => self.toggle_generating(deck_id),
            Act::Cards => self.start_cards(Some(vec![deck_id])),
            Act::More => self.modal = Some(Modal::Menu(Menu::write(deck_id))),
            Act::Export => self.modal = Some(Modal::Menu(Menu::export(deck_id))),
            Act::AddNotes => self.pick_notes(NotesTarget::Deck(deck_id)),
            Act::DeleteItem => {
                if let Some(id) = selected {
                    self.modal = Some(Modal::Confirm {
                        text: "Delete this question and its history? (y/n)".into(),
                        purpose: Purpose::DeleteItem(id),
                    });
                }
            }
            Act::DeleteDeck => self.confirm_delete_deck(deck_id, &name),
            Act::Help => self.modal = Some(Modal::Help),
            Act::AddCategory => {
                self.modal = Some(Modal::Prompt {
                    title: "New category: name".into(),
                    input: TextInput::default(),
                    purpose: Purpose::AddCategory(deck_id),
                });
            }
            Act::RenameCategory => {
                if let Some((old, _)) = category {
                    self.modal = Some(Modal::Prompt {
                        title: format!(
                            "Rename \"{old}\" (give another category's name to merge them)"
                        ),
                        input: TextInput::new(&old),
                        purpose: Purpose::RenameCategory(deck_id, old),
                    });
                }
            }
            Act::DeleteCategory => {
                if let Some((old, n)) = category {
                    self.modal = Some(Modal::Prompt {
                        title: format!(
                            "Delete \"{old}\": move its {n} question{} to which category? (empty: none)",
                            plural(n)
                        ),
                        input: TextInput::default(),
                        purpose: Purpose::DeleteCategory(deck_id, old),
                    });
                }
            }
            Act::Tidy => self.tidy_categories(deck_id, &name),
            Act::Propose => self.propose_categories(deck_id, &name),
            Act::Refile => self.refile_questions(deck_id),
            Act::Down | Act::Up => {}
        }
    }

    /// What a choice in a menu does.
    pub(super) fn run_then(&mut self, then: Then) {
        match then {
            Then::Backup(deck) => self.pick_export_folder(ExportKind::Backup(deck)),
            Then::Share(deck) => self.pick_export_folder(ExportKind::Share(deck)),
            Then::Anki(deck) => self.pick_export_folder(ExportKind::Anki(deck)),
            Then::WriteMore(deck) => {
                let count = match self.cfg.generation.count {
                    0 => 5,
                    n => n,
                };
                if self.spawn_generation(deck, vec![], count) {
                    self.set_status(format!(
                        "Generating {count} new questions in the background…"
                    ));
                }
            }
            Then::Rebuild(deck) => self.ask_regenerate(deck),
            Then::NewFromNotes => {
                self.modal = Some(Modal::Prompt {
                    title: "New deck from notes: name".into(),
                    input: TextInput::default(),
                    purpose: Purpose::NewDeck,
                });
            }
            Then::ImportFile => {
                self.modal = Some(Modal::FilePicker(Box::new(FilePicker::new(
                    &self.import_dir,
                ))));
            }
        }
    }

    /// Open the folder browser for an export, starting where the last one went.
    fn pick_export_folder(&mut self, kind: ExportKind) {
        let start = if self.export_dir.as_os_str().is_empty() {
            self.cfg.export_folder()
        } else {
            self.export_dir.clone()
        };
        self.modal = Some(Modal::FilePicker(Box::new(FilePicker::folder(
            &start, kind,
        ))));
    }

    /// A folder was chosen for an export: ask for the file name, ready filled in.
    pub(super) fn export_folder_chosen(&mut self, kind: ExportKind, dir: &std::path::Path) {
        self.export_dir = dir.to_path_buf();
        let (deck, file, title, purpose): (_, _, _, fn(DeckId) -> Purpose) = match kind {
            ExportKind::Backup(d) => (
                d,
                ".meno",
                "Export deck, with your progress (.meno)",
                Purpose::Export,
            ),
            ExportKind::Share(d) => (
                d,
                ".meno",
                "Export to share, without your progress (.meno)",
                Purpose::ExportShare,
            ),
            ExportKind::Anki(d) => (
                d,
                "-anki.txt",
                "Export for Anki import (tab-separated)",
                Purpose::ExportAnki,
            ),
        };
        let name = self
            .store
            .deck(deck)
            .ok()
            .flatten()
            .map(|d| file_stem(&d.name))
            .unwrap_or_else(|| "deck".into());
        let path = dir.join(format!("{name}{file}"));
        self.modal = Some(Modal::Prompt {
            title: title.into(),
            input: TextInput::new(&path.to_string_lossy()),
            purpose: purpose(deck),
        });
    }

    /// Say what regenerating would do, and ask before doing it.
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
        self.modal = Some(Modal::Confirm {
            text: format!(
                "Replace {} question{} with {} new ones written from your {} note{}? Their study history is lost. (y/n)",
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

impl App {
    /// `t`: write new questions while studying this deck, or study only the
    /// questions it already has.
    fn toggle_generating(&mut self, deck: DeckId) {
        let now = match self.store.deck_generates(deck) {
            Ok(v) => !v.unwrap_or(self.cfg.study.generate_in_endless),
            Err(e) => return self.set_error(e.to_string()),
        };
        if let Err(e) = self.store.set_deck_generates(deck, Some(now)) {
            return self.set_error(e.to_string());
        }
        self.set_status(if now {
            "New questions will be written as you study"
        } else {
            "Studying only the questions already in the deck"
        });
        self.refresh_current();
    }
}

impl App {
    /// `T`: ask the model to merge the deck's categories into a few broad ones.
    fn tidy_categories(&mut self, deck: DeckId, name: &str) {
        let names = match self.store.categories(deck) {
            Ok(n) => n,
            Err(e) => return self.set_error(e.to_string()),
        };
        if names.len() <= meno_core::categories::MAX_CATEGORIES {
            let n = names.len();
            return self.set_status(if n == 0 {
                "This deck has no categories yet. Press P to find them in your notes".to_string()
            } else if n < meno_core::categories::MIN_CATEGORIES {
                format!("This deck has only {n} categories, so there is nothing to merge. Press P to find the rest in your notes")
            } else {
                format!("This deck has {n} categories, already within 10 to 15. r merges two")
            });
        }
        self.jobs
            .consolidate(self.derived.llm.clone(), deck, name.to_string(), names);
        self.set_status("Asking the model how to group the categories…");
    }

    /// The model's merge plan has arrived: show what it would do and ask.
    pub(super) fn on_consolidated(
        &mut self,
        deck: DeckId,
        plan: Result<Vec<(String, String)>, String>,
    ) {
        let plan = match plan {
            Ok(p) if !p.is_empty() => p,
            Ok(_) => return self.set_error("The model didn't suggest a grouping. Try again"),
            Err(e) => return self.set_error(e),
        };
        let mut groups: Vec<(String, usize)> = Vec::new();
        for (_, new) in &plan {
            match groups.iter_mut().find(|(n, _)| n == new) {
                Some((_, c)) => *c += 1,
                None => groups.push((new.clone(), 1)),
            }
        }
        let list: Vec<String> = groups.iter().map(|(n, c)| format!("{n} ({c})")).collect();
        self.pending_merge = Some((deck, plan));
        self.modal = Some(Modal::Confirm {
            text: format!(
                "Merge {} topics into {} categories: {}? Questions and mastery move with them. (y/n)",
                groups.iter().map(|(_, c)| c).sum::<usize>(),
                groups.len(),
                list.join(", ")
            ),
            purpose: Purpose::ApplyMerge,
        });
    }

    /// Prompt answers for the category keys.
    pub(super) fn category_prompt(&mut self, purpose: Purpose, value: String) {
        let value = value.trim().to_string();
        let result = match purpose {
            Purpose::AddCategory(deck) if !value.is_empty() => self
                .store
                .add_categories(deck, std::slice::from_ref(&value))
                .map(|_| format!("Category \"{value}\" added")),
            Purpose::RenameCategory(deck, old) if !value.is_empty() => self
                .store
                .rename_category(deck, &old, &value)
                .map(|_| format!("Renamed to \"{value}\"")),
            Purpose::DeleteCategory(deck, old) => {
                let into = self
                    .store
                    .categories(deck)
                    .ok()
                    .and_then(|l| l.into_iter().find(|c| c.eq_ignore_ascii_case(&value)))
                    .filter(|c| *c != old);
                if !value.is_empty() && into.is_none() {
                    return self
                        .set_error(format!("There is no other category called \"{value}\""));
                }
                self.store
                    .delete_category(deck, &old, into.as_deref())
                    .map(|_| format!("Deleted \"{old}\""))
            }
            _ => return,
        };
        match result {
            Ok(message) => {
                self.set_status(message);
                self.refresh_current();
            }
            Err(e) => self.set_error(e.to_string()),
        }
    }

    /// The merge was confirmed.
    pub(super) fn apply_merge(&mut self) {
        let Some((deck, plan)) = self.pending_merge.take() else {
            return;
        };
        match self.store.apply_merge(deck, &plan) {
            Ok(()) => {
                self.set_status("Categories merged");
                self.refresh_current();
            }
            Err(e) => self.set_error(e.to_string()),
        }
    }
}

impl App {
    /// `P`: ask the model for categories that cover all of the deck's notes,
    /// beyond the ones it has.
    fn propose_categories(&mut self, deck: DeckId, name: &str) {
        let plan = meno_core::session::jobs::category_plan(&self.store, deck);
        if plan.sample.is_empty() {
            return self.set_error("This deck has no notes to find categories in. Add some with a");
        }
        let existing = self.store.categories(deck).unwrap_or_default();
        self.jobs.propose(
            self.derived.llm.clone(),
            deck,
            name.to_string(),
            plan,
            existing,
        );
        self.set_status("Reading across all your notes to find categories…");
    }

    pub(super) fn on_proposed(&mut self, deck: DeckId, names: Result<Vec<String>, String>) {
        let names = match names {
            Ok(n) => n,
            Err(e) => return self.set_error(e),
        };
        let added = match self.store.add_categories(deck, &names) {
            Ok(n) => n,
            Err(e) => return self.set_error(e.to_string()),
        };
        let _ = self.store.set_categories_stale(deck, false);
        self.refresh_current();
        self.set_status(if added == 0 {
            "The categories already cover your notes".to_string()
        } else {
            format!("Added {added} categories: {}", names.join(", "))
        });
    }
}

impl App {
    /// `R`: have the model file every question under the deck's categories again.
    fn refile_questions(&mut self, deck: DeckId) {
        let categories = self.store.categories(deck).unwrap_or_default();
        if categories.len() < 2 {
            return self.set_error("A deck needs at least two categories to file questions under");
        }
        let questions: Vec<_> = match self.store.items(deck) {
            Ok(items) => items
                .into_iter()
                .map(|i| (i.id, i.draft.display_prompt()))
                .collect(),
            Err(e) => return self.set_error(e.to_string()),
        };
        if questions.is_empty() {
            return self.set_status("There are no questions to file");
        }
        let n = questions.len();
        self.jobs
            .refile(self.derived.llm.clone(), deck, categories, questions);
        self.set_status(format!("Filing {n} questions under the categories…"));
    }

    pub(super) fn on_refiled(
        &mut self,
        deck: DeckId,
        filed: Result<Vec<(meno_core::store::ItemId, String)>, String>,
    ) {
        let filed = match filed {
            Ok(f) => f,
            Err(e) => return self.set_error(e),
        };
        for (item, name) in &filed {
            if let Err(e) = self.store.set_item_category(*item, name) {
                return self.set_error(e.to_string());
            }
        }
        let _ = self.store.drop_unlisted_mastery(deck);
        self.refresh_current();
        self.set_status(format!(
            "Filed {} questions under the categories",
            filed.len()
        ));
    }
}
