//! Notes: adding them to a deck, checking what a model read from an image,
//! and the first batch of questions for a deck made from notes.

use std::path::PathBuf;
use std::sync::Arc;

use meno_core::ingest::{self, Extracted, NoteSource};
use meno_core::llm::Llm;
use meno_core::model::DeckDraft;
use meno_core::session::intake::{Intake, Next};
use meno_core::store::DeckId;

use super::{App, Modal};
use crate::picker::{FilePicker, NotesTarget};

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
    pub(super) fn notes_chosen(&mut self, target: NotesTarget, paths: &[PathBuf]) {
        let Some(first) = paths.first() else {
            return;
        };
        if let Some(dir) = first.parent().filter(|_| !first.is_dir()) {
            self.import_dir = dir.to_path_buf();
        } else if first.is_dir() {
            self.import_dir = first.to_path_buf();
        }
        let gathered = match ingest::gather(paths) {
            Ok(g) => g,
            Err(e) => return self.set_error(format!("{}: {e}", first.display())),
        };
        if gathered.files.is_empty() {
            return self
                .set_error("No readable notes there (md, txt, pdf, docx, html, epub, png, jpg)");
        }
        let target_is_new = matches!(target, NotesTarget::New(_));
        let (deck, first_batch) = match target {
            NotesTarget::Deck(id) => (
                id,
                meno_core::session::jobs::batch_for_added_notes(&self.store, &self.cfg, id),
            ),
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
        let (intake, report) = Intake::add(&mut self.store, deck, batch, first_batch);
        match report.say() {
            Some((text, true)) => self.set_error(text),
            Some((text, false)) => self.set_status(text),
            None => {}
        }
        self.continue_intake(intake);
    }

    /// Answer the image-note review: keep it or drop it, then move on.
    pub(super) fn review_note(&mut self, mut review: Intake, keep: bool) {
        if let Err(e) = review.decide(&mut self.store, keep) {
            self.set_error(e);
        }
        self.continue_intake(review);
    }

    /// Show the next image note to check, or finish if none are left.
    fn continue_intake(&mut self, intake: Intake) {
        if intake.current().is_some() {
            self.modal = Some(Modal::Note(Box::new(intake)));
        } else {
            self.finish_intake(intake);
        }
    }

    /// End the review (what is left is dropped) and write the first questions.
    pub(super) fn finish_intake(&mut self, intake: Intake) {
        let deck = intake.deck();
        match intake.finish(&self.store) {
            Next::Nothing => {}
            Next::Write(count) => {
                if self.spawn_generation(deck, vec![], count) {
                    self.set_status(format!(
                        "Writing {count} questions from your notes in the background…"
                    ));
                }
            }
            Next::NoNotes => {
                // The reason each file failed is already on screen; do not bury it.
                if !self.status.as_ref().is_some_and(|s| s.error) {
                    self.set_error(
                        "No notes could be read, so there is nothing to write questions from",
                    );
                }
            }
        }
        self.refresh_current();
    }
}
