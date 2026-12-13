//! Adding notes to a deck: what was stored, the notes a model read from
//! images that wait for the person to check them, and whether the questions
//! for a new deck should be written once that is over. Both front-ends use it.

use crate::ingest::{self, Extracted};
use crate::store::{DeckId, Store};

/// What a batch of notes came to.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// How many notes were stored at once.
    pub added: usize,
    /// Files that could not be added, with why.
    pub failed: Vec<String>,
    /// Things worth knowing about notes that were added, such as skipped pages.
    pub warnings: Vec<String>,
}

impl Report {
    /// One line to tell the person, and whether it is a problem. None when
    /// there is nothing to say.
    pub fn say(&self) -> Option<(String, bool)> {
        let mut parts = Vec::new();
        if self.added > 0 {
            let s = if self.added == 1 { "" } else { "s" };
            parts.push(format!("Added {} note{s}", self.added));
        }
        parts.extend(self.failed.iter().cloned());
        parts.extend(self.warnings.iter().cloned());
        let problem = !self.failed.is_empty() || !self.warnings.is_empty();
        (!parts.is_empty()).then(|| (parts.join(". "), problem))
    }
}

/// What to do once every image note has been decided.
#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    /// Nothing more.
    Nothing,
    /// Write this many questions from the deck's notes.
    Write(usize),
    /// Questions were wanted but the deck has no notes to write them from.
    NoNotes,
}

/// A batch of notes in progress: the image notes still to be checked.
#[derive(Debug)]
pub struct Intake {
    deck: DeckId,
    notes: Vec<Extracted>,
    at: usize,
    /// Questions to write when it is over (a deck just made from notes).
    first_batch: Option<usize>,
}

impl Intake {
    /// Store the text notes of `batch` and hold the image notes for checking:
    /// a model read them, so the person sees the text before it is kept.
    pub fn add(
        store: &mut Store,
        deck: DeckId,
        batch: Vec<Result<Extracted, String>>,
        first_batch: Option<usize>,
    ) -> (Intake, Report) {
        let added = ingest::store_batch(store, deck, batch);
        let report = Report {
            added: added.stored.len(),
            failed: added.failed,
            warnings: added.warnings,
        };
        let intake = Intake {
            deck,
            notes: added.to_confirm,
            at: 0,
            first_batch,
        };
        (intake, report)
    }

    pub fn deck(&self) -> DeckId {
        self.deck
    }

    /// The image note being checked, if any are left.
    pub fn current(&self) -> Option<&Extracted> {
        self.notes.get(self.at)
    }

    /// The image notes still to be checked, the current one first.
    pub fn waiting(&self) -> &[Extracted] {
        &self.notes[self.at.min(self.notes.len())..]
    }

    /// Keep or drop the current note and move to the next.
    pub fn decide(&mut self, store: &mut Store, keep: bool) -> Result<(), String> {
        let Some(note) = self.notes.get(self.at) else {
            return Ok(());
        };
        self.at += 1;
        if keep {
            ingest::add_note(store, self.deck, note).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// End the check (any notes not yet decided are dropped) and say whether
    /// questions should be written now.
    pub fn finish(self, store: &Store) -> Next {
        let Some(count) = self.first_batch else {
            return Next::Nothing;
        };
        match store.notes(self.deck) {
            Ok(n) if !n.is_empty() => Next::Write(count),
            _ => Next::NoNotes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DeckDraft;

    fn note(name: &str, from_image: bool) -> Result<Extracted, String> {
        Ok(Extracted {
            filename: name.into(),
            text: format!("text of {name}"),
            from_image,
            warning: None,
        })
    }

    fn store() -> (Store, DeckId) {
        let mut s = Store::open_in_memory().unwrap();
        let d = s
            .import_deck(&DeckDraft {
                name: "D".into(),
                ..Default::default()
            })
            .unwrap();
        (s, d)
    }

    #[test]
    fn text_notes_are_stored_and_image_notes_wait_to_be_checked() {
        let (mut s, d) = store();
        let batch = vec![
            note("a.md", false),
            note("p.png", true),
            Err("x.exe: no".into()),
        ];
        let (mut intake, report) = Intake::add(&mut s, d, batch, Some(5));
        assert_eq!(report.added, 1);
        assert_eq!(
            report.say().unwrap(),
            ("Added 1 note. x.exe: no".into(), true)
        );
        assert_eq!(intake.current().unwrap().filename, "p.png");
        assert_eq!(s.notes(d).unwrap().len(), 1, "the image is not saved yet");
        intake.decide(&mut s, true).unwrap();
        assert!(intake.current().is_none());
        assert_eq!(s.notes(d).unwrap().len(), 2);
        assert_eq!(intake.finish(&s), Next::Write(5));
    }

    #[test]
    fn dropping_every_image_leaves_nothing_to_write_from() {
        let (mut s, d) = store();
        let (mut intake, _) = Intake::add(&mut s, d, vec![note("p.png", true)], Some(5));
        intake.decide(&mut s, false).unwrap();
        assert_eq!(intake.finish(&s), Next::NoNotes);
    }

    #[test]
    fn an_existing_deck_writes_nothing_unless_asked() {
        let (mut s, d) = store();
        let (intake, report) = Intake::add(&mut s, d, vec![note("a.md", false)], None);
        assert_eq!(report.say().unwrap(), ("Added 1 note".into(), false));
        assert_eq!(intake.finish(&s), Next::Nothing);
    }
}
