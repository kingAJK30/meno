//! Notes: the user's own source material for a deck. Only extracted text is
//! stored, split into chunks so that each generation call can draw on the
//! parts of the notes it has used least.

use rusqlite::params;

use crate::store::{DeckId, ItemId, Result, Store};

pub type NoteId = i64;

/// One stored note, without its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteInfo {
    pub id: NoteId,
    pub filename: String,
    pub added_at: i64,
    pub chars: usize,
    /// Whitespace-separated words, counted by the database.
    pub words: usize,
    pub chunks: usize,
}

/// SQL for the number of words in the note `n`: whitespace becomes single
/// spaces, then the spaces are counted.
const WORDS: &str = "(SELECT CASE WHEN LENGTH(w) = 0 THEN 0 ELSE LENGTH(w) - LENGTH(REPLACE(w, ' ', '')) + 1 END
     FROM (SELECT TRIM(REPLACE(REPLACE(REPLACE(REPLACE(REPLACE(n.text, char(10), ' '), char(13), ' '), char(9), ' '), '  ', ' '), '  ', ' ')) AS w))";

/// A piece of a note, as sampled for generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub note_id: NoteId,
    pub text: String,
}

impl Store {
    /// Add a note to a deck. A note with the same filename already in the deck
    /// is replaced, along with its chunks; items written from the old copy
    /// keep existing but lose their link.
    pub fn add_note(
        &mut self,
        deck: DeckId,
        filename: &str,
        text: &str,
        chunks: &[String],
    ) -> Result<NoteId> {
        let tx = self.conn().unchecked_transaction()?;
        tx.execute(
            "DELETE FROM notes WHERE deck_id = ?1 AND filename = ?2",
            params![deck, filename],
        )?;
        tx.execute(
            "INSERT INTO notes (deck_id, filename, text) VALUES (?1, ?2, ?3)",
            params![deck, filename, text],
        )?;
        let id = tx.last_insert_rowid();
        for (pos, c) in chunks.iter().enumerate() {
            tx.execute(
                "INSERT INTO chunks (note_id, position, text) VALUES (?1, ?2, ?3)",
                params![id, pos as i64, c],
            )?;
        }
        tx.commit()?;
        Ok(id)
    }

    pub fn notes(&self, deck: DeckId) -> Result<Vec<NoteInfo>> {
        let mut stmt = self.conn().prepare(&format!(
            "SELECT n.id, n.filename, n.added_at, LENGTH(n.text), {WORDS},
                    (SELECT COUNT(*) FROM chunks c WHERE c.note_id = n.id)
             FROM notes n WHERE n.deck_id = ?1 ORDER BY n.added_at, n.id"
        ))?;
        let rows = stmt.query_map([deck], |r| {
            Ok(NoteInfo {
                id: r.get(0)?,
                filename: r.get(1)?,
                added_at: r.get(2)?,
                chars: r.get::<_, i64>(3)? as usize,
                words: r.get::<_, i64>(4)? as usize,
                chunks: r.get::<_, i64>(5)? as usize,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// The full extracted text of a note.
    pub fn note_text(&self, id: NoteId) -> Result<Option<String>> {
        use rusqlite::OptionalExtension;
        Ok(self
            .conn()
            .query_row("SELECT text FROM notes WHERE id = ?1", [id], |r| r.get(0))
            .optional()?)
    }

    /// Delete a note. Its items stay; their link is cleared.
    pub fn delete_note(&mut self, id: NoteId) -> Result<()> {
        self.conn()
            .execute("DELETE FROM notes WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Up to `n` chunks of the deck's notes, least used first (ties broken at
    /// random), each counted as used once more.
    pub fn sample_chunks(&self, deck: DeckId, n: usize) -> Result<Vec<Chunk>> {
        let mut stmt = self.conn().prepare(
            "SELECT c.id, c.note_id, c.text FROM chunks c
             JOIN notes n ON n.id = c.note_id
             WHERE n.deck_id = ?1 ORDER BY c.used, RANDOM() LIMIT ?2",
        )?;
        let rows: Vec<(i64, Chunk)> = stmt
            .query_map(params![deck, n as i64], |r| {
                Ok((
                    r.get(0)?,
                    Chunk {
                        note_id: r.get(1)?,
                        text: r.get(2)?,
                    },
                ))
            })?
            .collect::<std::result::Result<_, _>>()?;
        for (id, _) in &rows {
            self.conn()
                .execute("UPDATE chunks SET used = used + 1 WHERE id = ?1", [id])?;
        }
        Ok(rows.into_iter().map(|(_, c)| c).collect())
    }

    /// The deck a note belongs to.
    pub fn notes_deck(&self, note: NoteId) -> Result<Option<DeckId>> {
        use rusqlite::OptionalExtension;
        Ok(self
            .conn()
            .query_row("SELECT deck_id FROM notes WHERE id = ?1", [note], |r| {
                r.get(0)
            })
            .optional()?)
    }

    /// Record which note an item was written from.
    pub fn link_item_to_note(&self, item: ItemId, note: Option<NoteId>) -> Result<()> {
        self.conn().execute(
            "UPDATE items SET note_id = ?1 WHERE id = ?2",
            params![note, item],
        )?;
        Ok(())
    }

    /// The note an item was written from, if it still exists.
    pub fn item_note(&self, item: ItemId) -> Result<Option<NoteId>> {
        use rusqlite::OptionalExtension;
        Ok(self
            .conn()
            .query_row("SELECT note_id FROM items WHERE id = ?1", [item], |r| {
                r.get::<_, Option<i64>>(0)
            })
            .optional()?
            .flatten())
    }
}

/// Where a generated question came from: the note, and the passage in it that
/// best matches the question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Citation {
    pub note: NoteId,
    pub filename: String,
    /// The best-matching sentence or two of the note; empty when nothing in
    /// the note resembles the question.
    pub excerpt: String,
}

/// The longest excerpt shown, in characters.
const EXCERPT_CHARS: usize = 280;

/// Words worth matching on: lower-case, at least three letters or digits.
fn words(s: &str) -> std::collections::HashSet<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 3)
        .map(str::to_lowercase)
        .collect()
}

/// Cut `s` at a word boundary near `max` characters, with an ellipsis.
fn clip(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max {
        return s;
    }
    let cut: String = s.chars().take(max).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head);
    format!("{cut}…")
}

/// The sentence of `text` that shares most with the question and its answers
/// (an answer word counts double), with the sentence after it when there is
/// room. `None` when no sentence shares a word.
pub fn best_passage(text: &str, draft: &crate::model::ItemDraft) -> Option<String> {
    let question = words(&draft.display_prompt());
    let answers = words(&draft.accepted_answers().join(" "));
    let sentences: Vec<&str> = text
        .split(['\n', '.', '!', '?', ';'])
        .map(str::trim)
        .filter(|s| s.chars().count() >= 12)
        .collect();
    let score = |s: &str| {
        let w = words(s);
        w.intersection(&question).count() + 2 * w.intersection(&answers).count()
    };
    let (best, top) = sentences
        .iter()
        .enumerate()
        .map(|(i, s)| (i, score(s)))
        .max_by_key(|&(i, sc)| (sc, std::cmp::Reverse(i)))?;
    if top == 0 {
        return None;
    }
    let mut out = sentences[best].to_string();
    if out.chars().count() < EXCERPT_CHARS / 2 {
        if let Some(next) = sentences.get(best + 1) {
            out = format!("{out}. {next}");
        }
    }
    Some(clip(&out, EXCERPT_CHARS))
}

impl Store {
    /// Where an item came from, when it was written from a note that is still
    /// in the deck. The passage is found by matching, not stored, so it works
    /// for questions written before this was recorded.
    pub fn citation(&self, item: ItemId) -> Result<Option<Citation>> {
        use rusqlite::OptionalExtension;
        let Some(note) = self.item_note(item)? else {
            return Ok(None);
        };
        let found: Option<(String, String)> = self
            .conn()
            .query_row(
                "SELECT filename, text FROM notes WHERE id = ?1",
                [note],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (Some((filename, text)), Some(it)) = (found, self.item(item)?) else {
            return Ok(None);
        };
        Ok(Some(Citation {
            note,
            filename,
            excerpt: best_passage(&text, &it.draft).unwrap_or_default(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::parse_deck;
    use crate::model::DeckDraft;
    use crate::store::Source;

    #[test]
    fn words_are_counted_across_lines_and_blank_runs() {
        let (mut s, d) = store_with_deck();
        s.add_note(d, "a.md", "One two\n\n three\t four  five\n", &[])
            .unwrap();
        s.add_note(d, "b.md", "   ", &[]).unwrap();
        let words: Vec<usize> = s.notes(d).unwrap().iter().map(|n| n.words).collect();
        assert_eq!(words, [5, 0]);
    }

    fn store_with_deck() -> (Store, DeckId) {
        let mut s = Store::open_in_memory().unwrap();
        let d = s
            .import_deck(&DeckDraft {
                name: "D".into(),
                ..Default::default()
            })
            .unwrap();
        (s, d)
    }

    fn chunks(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("chunk {i}")).collect()
    }

    #[test]
    fn a_note_is_stored_listed_and_deleted() {
        let (mut s, d) = store_with_deck();
        let id = s.add_note(d, "a.md", "hello world", &chunks(2)).unwrap();
        let list = s.notes(d).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(
            (list[0].filename.as_str(), list[0].chars, list[0].chunks),
            ("a.md", 11, 2)
        );
        assert_eq!(s.note_text(id).unwrap().as_deref(), Some("hello world"));
        s.delete_note(id).unwrap();
        assert!(s.notes(d).unwrap().is_empty());
        assert!(
            s.sample_chunks(d, 5).unwrap().is_empty(),
            "chunks go with the note"
        );
    }

    #[test]
    fn re_adding_a_file_replaces_the_old_copy() {
        let (mut s, d) = store_with_deck();
        s.add_note(d, "a.md", "old", &chunks(3)).unwrap();
        let new = s.add_note(d, "a.md", "newer text", &chunks(1)).unwrap();
        let list = s.notes(d).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, new);
        assert_eq!(list[0].chunks, 1);
    }

    #[test]
    fn sampling_prefers_the_least_used_chunks() {
        let (mut s, d) = store_with_deck();
        s.add_note(d, "a.md", "x", &chunks(6)).unwrap();
        let first: Vec<_> = s
            .sample_chunks(d, 3)
            .unwrap()
            .into_iter()
            .map(|c| c.text)
            .collect();
        let second: Vec<_> = s
            .sample_chunks(d, 3)
            .unwrap()
            .into_iter()
            .map(|c| c.text)
            .collect();
        assert!(
            first.iter().all(|c| !second.contains(c)),
            "the second sample covers what the first did not: {first:?} {second:?}"
        );
        assert_eq!(
            s.sample_chunks(d, 100).unwrap().len(),
            6,
            "never more than exist"
        );
    }

    #[test]
    fn deleting_a_note_keeps_its_items_and_clears_the_link() {
        let (mut s, d) = store_with_deck();
        let note = s.add_note(d, "a.md", "x", &chunks(1)).unwrap();
        let item = parse_deck("Q: q?\nA: a\n").unwrap().items.remove(0);
        let id = s.add_item(d, &item, Source::Ai).unwrap();
        s.link_item_to_note(id, Some(note)).unwrap();
        assert_eq!(s.item_note(id).unwrap(), Some(note));
        s.delete_note(note).unwrap();
        assert!(s.item(id).unwrap().is_some());
        assert_eq!(s.item_note(id).unwrap(), None);
    }

    #[test]
    fn an_item_cites_the_sentence_of_its_note_that_matches_it() {
        let (mut s, d) = store_with_deck();
        let text = "Cells divide by mitosis. The mitochondrion produces most of the cell's ATP through oxidative phosphorylation. Ribosomes build proteins.";
        let note = s
            .add_note(d, "cells.md", text, &[text.to_string()])
            .unwrap();
        let item =
            parse_deck("Q: What organelle produces most of the cell's ATP?\nA: Mitochondrion\n")
                .unwrap()
                .items
                .remove(0);
        let id = s.add_item(d, &item, Source::Ai).unwrap();
        assert_eq!(s.citation(id).unwrap(), None, "not linked, so no citation");
        s.link_item_to_note(id, Some(note)).unwrap();
        let c = s.citation(id).unwrap().expect("a citation");
        assert_eq!(c.filename, "cells.md");
        assert!(
            c.excerpt
                .starts_with("The mitochondrion produces most of the cell's ATP"),
            "{c:?}"
        );
        assert!(!c.excerpt.contains("Cells divide"));
        s.delete_note(note).unwrap();
        assert_eq!(s.citation(id).unwrap(), None, "the note is gone");
    }

    #[test]
    fn a_note_that_resembles_nothing_is_cited_by_name_alone() {
        let (mut s, d) = store_with_deck();
        let note = s
            .add_note(d, "x.md", "Completely unrelated prose here.", &[])
            .unwrap();
        let item = parse_deck("Q: Capital of France?\nA: Paris\n")
            .unwrap()
            .items
            .remove(0);
        let id = s.add_item(d, &item, Source::Ai).unwrap();
        s.link_item_to_note(id, Some(note)).unwrap();
        let c = s.citation(id).unwrap().unwrap();
        assert_eq!((c.filename.as_str(), c.excerpt.as_str()), ("x.md", ""));
    }

    #[test]
    fn deleting_a_deck_removes_its_notes() {
        let (mut s, d) = store_with_deck();
        s.add_note(d, "a.md", "x", &chunks(1)).unwrap();
        s.delete_deck(d).unwrap();
        let n: i64 = s
            .conn()
            .query_row("SELECT COUNT(*) FROM chunks", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }
}
