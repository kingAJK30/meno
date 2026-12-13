//! Notes: adding them to a deck, checking what a model read from an image,
//! and the first batch of questions for a deck made from notes.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use meno_core::ingest::{self, Extracted, NoteSource};
use meno_core::llm::Llm;
use meno_core::model::DeckDraft;
use meno_core::store::DeckId;

use super::{App, Modal};
use crate::picker::{FilePicker, NotesTarget};

/// Image notes waiting for the user to look at what the model read.
pub struct NoteReview {
    pub deck: DeckId,
    pub current: Extracted,
    pub rest: VecDeque<Extracted>,
    /// Questions to write once the review is over (a deck just made from notes).
    pub first_batch: Option<usize>,
}

impl App {
    /// Open the picker to choose notes for a new deck or an existing one.
    pub(super) fn pick_notes(&mut self, target: NotesTarget) {
        self.modal = Some(Modal::FilePicker(Box::new(FilePicker::notes(
            &self.import_dir,
            target,
        ))));
    }

    /// The first step of "New deck": the name is chosen, so choose the notes.
    pub(super) fn start_new_deck(&mut self, name: String) {
        if name.is_empty() {
            return;
        }
        match self.store.decks() {
            Ok(decks) if decks.iter().any(|d| d.name == name) => {
                self.set_error(format!("A deck named \"{name}\" already exists"));
            }
            Ok(_) => self.pick_notes(NotesTarget::New(name)),
            Err(e) => self.set_error(e.to_string()),
        }
    }

    fn vision(&self) -> Option<Arc<dyn Llm>> {
        self.cfg.llm.vision().map(|c| (self.factory)(&c))
    }

    /// The user chose a file or folder of notes.
    pub(super) fn notes_chosen(&mut self, target: NotesTarget, path: &Path) {
        if let Some(dir) = path.parent().filter(|_| !path.is_dir()) {
            self.import_dir = dir.to_path_buf();
        } else if path.is_dir() {
            self.import_dir = path.to_path_buf();
        }
        let gathered = match ingest::gather(&[PathBuf::from(path)]) {
            Ok(g) => g,
            Err(e) => return self.set_error(format!("{}: {e}", path.display())),
        };
        if gathered.files.is_empty() {
            return self
                .set_error("No readable notes there (md, txt, pdf, docx, html, epub, png, jpg)");
        }
        let target_is_new = matches!(target, NotesTarget::New(_));
        let (deck, first_batch) = match target {
            NotesTarget::Deck(id) => {
                // Notes added to a deck queue question writing too: the first
                // batch for an empty deck, the usual batch otherwise.
                let empty = self
                    .store
                    .deck(id)
                    .ok()
                    .flatten()
                    .is_some_and(|d| d.item_count == 0);
                let n = if empty {
                    self.cfg.generation.first_batch
                } else {
                    self.cfg.generation.count
                };
                (id, (n > 0).then_some(n))
            }
            NotesTarget::New(name) => {
                let made = self.store.import_deck(&DeckDraft {
                    name,
                    ..Default::default()
                });
                match self.report(made) {
                    Some(id) => (id, Some(self.cfg.generation.first_batch)),
                    None => return,
                }
            }
        };
        let skipped = gathered.skipped.len();
        let sources = gathered.files.into_iter().map(NoteSource::Path).collect();
        let kit = ingest::ReaderKit::new(&self.cfg, self.vision());
        self.jobs.extract_notes(kit, deck, sources, first_batch);
        self.set_status(if skipped > 0 {
            format!("Reading notes… ({skipped} unsupported files skipped)")
        } else {
            "Reading notes…".to_string()
        });
        if target_is_new {
            self.back_to(Some(deck));
        }
    }

    /// The background read finished: save the text notes, queue the image
    /// notes for review, and start the first batch once nothing is waiting.
    pub(super) fn on_extracted(
        &mut self,
        deck: DeckId,
        batch: Vec<Result<Extracted, String>>,
        first_batch: Option<usize>,
    ) {
        let added = ingest::store_batch(&mut self.store, deck, batch);
        let mut parts = Vec::new();
        if !added.stored.is_empty() {
            parts.push(format!(
                "Added {} note{}",
                added.stored.len(),
                plural(added.stored.len())
            ));
        }
        if !added.failed.is_empty() {
            parts.push(added.failed.join("; "));
        }
        parts.extend(added.warnings.iter().cloned());
        let failed = !added.failed.is_empty() || !added.warnings.is_empty();
        if !parts.is_empty() {
            let text = parts.join(". ");
            if failed {
                self.set_error(text);
            } else {
                self.set_status(text);
            }
        }
        let mut waiting: VecDeque<Extracted> = added.to_confirm.into();
        match waiting.pop_front() {
            Some(current) => {
                self.modal = Some(Modal::Note(Box::new(NoteReview {
                    deck,
                    current,
                    rest: waiting,
                    first_batch,
                })));
            }
            None => self.write_first_batch(deck, first_batch),
        }
        self.refresh_current();
    }

    /// Answer the image-note review: keep it or drop it, then move on.
    pub(super) fn review_note(&mut self, mut review: Box<NoteReview>, keep: bool) {
        if keep {
            let saved = ingest::add_note(&mut self.store, review.deck, &review.current);
            if let Err(e) = saved {
                self.set_error(e.to_string());
            }
        }
        match review.rest.pop_front() {
            Some(next) => {
                review.current = next;
                self.modal = Some(Modal::Note(review));
            }
            None => {
                self.write_first_batch(review.deck, review.first_batch);
                self.refresh_current();
            }
        }
    }

    /// Ask for the first questions of a deck made from notes, if it has any notes.
    fn write_first_batch(&mut self, deck: DeckId, count: Option<usize>) {
        let Some(count) = count else { return };
        let has_notes = self
            .store
            .notes(deck)
            .map(|n| !n.is_empty())
            .unwrap_or(false);
        if !has_notes {
            // The reason each file failed is already on screen; do not bury it.
            if self.status.as_ref().is_some_and(|s| s.error) {
                return;
            }
            self.set_error("No notes could be read, so there is nothing to write questions from");
            return;
        }
        if self.spawn_generation(deck, vec![], count) {
            self.set_status(format!(
                "Writing {count} questions from your notes in the background…"
            ));
        }
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

impl App {
    /// Stop reviewing image notes: the rest are dropped, and writing questions goes ahead.
    pub(super) fn finish_review(&mut self, deck: DeckId, first_batch: Option<usize>) {
        self.write_first_batch(deck, first_batch);
        self.refresh_current();
    }
}
